//! The protocol state: the open documents, each project's analysis
//! session, and which projects an edit left dirty. One typed method per
//! message, called in the order the messages came; no I/O. A transport
//! sends what the methods return.
//!
//! Analysis waits for a quiet moment, as rust-analyzer's main loop
//! coalesces queued edits: an edit marks its project dirty, and the
//! transport calls [`Server::analyze`] once no edit is waiting. A request
//! analyzes the dirty projects first (`cli.lsp.diagnostics.before-response`),
//! so it reads a snapshot of the text the client sees.
#![allow(
    unused_variables,
    dead_code,
    clippy::needless_pass_by_value,
    reason = "#3265 skeleton: bodies are todo!()"
)]

use std::collections::{BTreeMap, BTreeSet};

use ls_types::{
    CodeActionParams, CodeActionResponse, CompletionParams, CompletionResponse,
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    DocumentFormattingParams, DocumentSymbolParams, DocumentSymbolResponse, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverParams, InitializeParams, InitializeResult,
    PublishDiagnosticsParams, TextEdit, Uri,
};

use crate::analysis::{Location, Projects, Session};
use crate::text::Encoding;

/// A JSON-RPC error a request answers with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseError {
    /// A JSON-RPC or LSP error code (`ls_types::error_codes`).
    pub code: i64,
    pub message: String,
}

/// What an analysis sends: the diagnostics notifications, and why each
/// project that could not load did not, for a log message.
#[derive(Debug, Default)]
pub struct Analyzed {
    pub publish: Vec<PublishDiagnosticsParams>,
    pub errors: Vec<String>,
}

/// One project's analysis, out of the server while it runs.
pub struct Job {
    root: String,
    session: Session,
    /// The open documents: project path, text, URI and version.
    open: Vec<(String, String, Uri, i32)>,
    /// The run's findings, or why the project could not load.
    result: Option<Result<Vec<crate::analysis::FileFindings>, String>>,
}

impl Job {
    /// Loads the project and checks the open texts
    /// ([`crate::analysis::check`]).
    pub fn run(&mut self, projects: &dyn Projects) {
        todo!()
    }
}

/// One open document.
struct Document {
    version: i32,
    text: String,
    /// Where it is, when a project holds it.
    at: Option<Location>,
}

/// One project with open documents.
#[derive(Default)]
struct ProjectState {
    session: Session,
    /// The URIs its last run published, so the next run empties those it
    /// no longer reports (`cli.lsp.diagnostics.publish`).
    published: BTreeSet<Uri>,
}

/// The language server's state.
pub struct Server {
    version: String,
    initialized: bool,
    shut_down: bool,
    encoding: Encoding,
    docs: BTreeMap<Uri, Document>,
    projects: BTreeMap<String, ProjectState>,
    dirty: BTreeSet<String>,
    /// Projects whose [`Job`] is out.
    running: BTreeSet<String>,
}

impl Server {
    /// A server that reports `version` as its own.
    #[must_use]
    pub fn new(version: &str) -> Self {
        todo!()
    }

    /// `initialize`: takes the position encoding and answers the
    /// capabilities (`cli.lsp.lifecycle.initialize`).
    pub fn initialize(
        &mut self,
        params: &InitializeParams,
    ) -> Result<InitializeResult, ResponseError> {
        todo!()
    }

    /// `shutdown` (`cli.lsp.lifecycle.shutdown`).
    pub fn shutdown(&mut self) {
        todo!()
    }

    /// Whether `shutdown` came: the exit status is 0 after it, 1 before
    /// (`cli.lsp.lifecycle.exit`).
    #[must_use]
    pub fn shut_down(&self) -> bool {
        todo!()
    }

    /// `textDocument/didOpen`: keeps the text and marks its project dirty
    /// (`cli.lsp.documents`).
    pub fn did_open(&mut self, projects: &dyn Projects, params: DidOpenTextDocumentParams) {
        todo!()
    }

    /// `textDocument/didChange`: applies the changes in order, in the
    /// session's encoding, and marks the project dirty.
    pub fn did_change(&mut self, params: DidChangeTextDocumentParams) {
        todo!()
    }

    /// `textDocument/didClose`: drops the text and marks the project dirty.
    pub fn did_close(&mut self, params: &DidCloseTextDocumentParams) {
        todo!()
    }

    /// Whether an edit is not yet analyzed: a project is dirty, or its job
    /// is out.
    #[must_use]
    pub fn pending(&self) -> bool {
        todo!()
    }

    /// Analyzes each dirty project: one `publishDiagnostics` per file to
    /// show or to empty (`cli.lsp.diagnostics.publish`), and the error of
    /// each project that cannot load, which keeps what it showed. The same
    /// as [`Server::start`], [`Job::run`] and [`Server::finish`] in turn.
    pub fn analyze(&mut self, projects: &dyn Projects) -> Analyzed {
        todo!()
    }

    /// Takes the dirty projects' analysis out of the server: each one's
    /// session and a copy of its open texts, so a transport can run them
    /// off its lock while edits keep arriving. A project whose job is out
    /// is not started again until it comes back. Cost: a copy of each
    /// dirty project's open texts.
    pub fn start(&mut self) -> Vec<Job> {
        todo!()
    }

    /// Puts a run job's session back and returns its notifications. An
    /// edit that came while it ran left its project dirty again, so the
    /// next [`Server::start`] covers every such edit in one run.
    pub fn finish(&mut self, job: Job) -> Analyzed {
        todo!()
    }

    /// `textDocument/hover` (`handlers::hover`).
    pub fn hover(&mut self, params: &HoverParams) -> Result<Option<Hover>, ResponseError> {
        todo!()
    }

    /// `textDocument/definition` (`handlers::definition`).
    pub fn goto_definition(
        &mut self,
        params: &GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>, ResponseError> {
        todo!()
    }

    /// `textDocument/documentSymbol` (`handlers::symbols`).
    pub fn document_symbol(
        &mut self,
        params: &DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>, ResponseError> {
        todo!()
    }

    /// `textDocument/completion` (`handlers::completion`).
    pub fn completion(
        &mut self,
        params: &CompletionParams,
    ) -> Result<Option<CompletionResponse>, ResponseError> {
        todo!()
    }

    /// `textDocument/formatting` (`handlers::formatting`).
    pub fn formatting(
        &mut self,
        params: &DocumentFormattingParams,
    ) -> Result<Option<Vec<TextEdit>>, ResponseError> {
        todo!()
    }

    /// `textDocument/codeAction` (`handlers::code_action`).
    pub fn code_action(
        &mut self,
        params: &CodeActionParams,
    ) -> Result<Option<CodeActionResponse>, ResponseError> {
        todo!()
    }
}
