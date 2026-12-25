//! The protocol state: the open documents and each project's analysis
//! session. One typed method per message, called in the order the
//! messages came; no I/O. A transport sends what the methods return.
//!
//! Nothing is analyzed on an edit: a request that needs the analysis runs
//! it then, over the documents' current texts (`analysis::resolve`), so a
//! burst of keystrokes costs nothing until the editor asks.

use std::collections::BTreeMap;

use ls_types::{
    CompletionItem, CompletionParams, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DocumentFormattingParams, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverParams, InitializeParams, InitializeResult,
    Location as Place, ReferenceParams, TextDocumentPositionParams, TextEdit, Uri,
};

use crate::analysis::{self, Found, Location, Projects, Session};
use crate::capabilities;
use crate::documentation::Stage;
use crate::handlers::completion::{self, ItemKey, Offered};
use crate::handlers::{definition, formatting, hover, references};
use crate::text::{Encoding, Lines, apply_change};

/// A JSON-RPC error a request answers with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseError {
    /// A JSON-RPC or LSP error code (`ls_types::error_codes`).
    pub code: i64,
    pub message: String,
}

/// The error of a request whose work failed.
fn failed(message: String) -> ResponseError {
    ResponseError {
        code: ls_types::error_codes::REQUEST_FAILED,
        message,
    }
}

/// JSON-RPC 2.0's code for a request the server cannot take now.
const INVALID_REQUEST: i64 = -32600;

/// One open document.
struct Document {
    version: i32,
    text: String,
    /// Where it is, when a project holds it.
    at: Option<Location>,
}

/// The language server's state.
pub struct Server {
    version: String,
    initialized: bool,
    shut_down: bool,
    encoding: Encoding,
    docs: BTreeMap<Uri, Document>,
    /// Each project with an open document, by its key.
    sessions: BTreeMap<String, Session>,
    /// The last completion list: its number, which its items' keys carry,
    /// and its run's texts, where those keys find their declarations.
    completed: (u32, Option<hd_driver::Texts<'static>>),
    formatter: Option<formatting::Formatter>,
    documentation: Option<Stage>,
}

impl Server {
    /// A server that reports `version` as its own.
    #[must_use]
    pub fn new(version: &str) -> Self {
        Server {
            version: version.to_owned(),
            initialized: false,
            shut_down: false,
            encoding: Encoding::Utf16,
            docs: BTreeMap::new(),
            sessions: BTreeMap::new(),
            completed: (0, None),
            formatter: None,
            documentation: None,
        }
    }

    /// Gives the server a formatter. One without says it cannot format.
    #[must_use]
    pub fn with_formatter(mut self, formatter: formatting::Formatter) -> Self {
        self.formatter = Some(formatter);
        self
    }

    /// Gives the server the documentation's stage. Without it a hover
    /// shows types only.
    #[must_use]
    pub fn with_documentation(mut self, stage: Stage) -> Self {
        self.documentation = Some(stage);
        self
    }

    /// `initialize`: takes the position encoding and answers the
    /// capabilities (`cli.lsp.lifecycle.initialize`).
    pub fn initialize(
        &mut self,
        params: &InitializeParams,
    ) -> Result<InitializeResult, ResponseError> {
        if self.initialized {
            return Err(ResponseError {
                code: INVALID_REQUEST,
                message: "the server is already initialized".to_owned(),
            });
        }
        self.initialized = true;
        self.encoding = capabilities::encoding(params);
        Ok(capabilities::initialize_result(
            self.encoding,
            self.formatter.is_some(),
            &self.version,
        ))
    }

    /// `shutdown` (`cli.lsp.lifecycle.shutdown`).
    pub fn shutdown(&mut self) {
        self.shut_down = true;
    }

    /// Whether `shutdown` came: the exit status is 0 after it, 1 before
    /// (`cli.lsp.lifecycle.exit`).
    #[must_use]
    pub fn shut_down(&self) -> bool {
        self.shut_down
    }

    /// `textDocument/didOpen`: keeps the text (`cli.lsp.documents`). A
    /// document no project holds (not a `.hd` file, or not a `file` URI)
    /// is kept and never analyzed.
    pub fn did_open(&mut self, projects: &dyn Projects, params: DidOpenTextDocumentParams) {
        let doc = params.text_document;
        let at = doc
            .uri
            .to_file_path()
            .and_then(|path| projects.locate(&path.to_string_lossy()));
        self.docs.insert(
            doc.uri,
            Document {
                version: doc.version,
                text: doc.text,
                at,
            },
        );
    }

    /// `textDocument/didChange`: applies the changes in order, in the
    /// session's encoding. Cost: each change is linear in the text before
    /// it.
    pub fn did_change(&mut self, params: DidChangeTextDocumentParams) {
        let Some(d) = self.docs.get_mut(&params.text_document.uri) else {
            return;
        };
        for change in params.content_changes {
            apply_change(&mut d.text, change.range, &change.text, self.encoding);
        }
        d.version = params.text_document.version;
    }

    /// `textDocument/didClose`: drops the text, and the project's session
    /// with its last open document.
    pub fn did_close(&mut self, params: &DidCloseTextDocumentParams) {
        let Some(Document { at: Some(at), .. }) = self.docs.remove(&params.text_document.uri)
        else {
            return;
        };
        if !self
            .docs
            .values()
            .any(|d| d.at.as_ref().is_some_and(|a| a.root == at.root))
        {
            self.sessions.remove(&at.root);
        }
    }

    /// `textDocument/formatting` (`cli.lsp.formatting`). The formatter
    /// reads the current document directly and never applies the edit.
    pub fn formatting(
        &mut self,
        params: &DocumentFormattingParams,
    ) -> Result<Option<Vec<TextEdit>>, ResponseError> {
        let (Some(document), Some(formatter)) = (
            self.docs.get(&params.text_document.uri),
            &mut self.formatter,
        ) else {
            return Ok(None);
        };
        formatting::format(formatter, &document.text, self.encoding)
            .map(Some)
            .map_err(failed)
    }

    /// `textDocument/hover` (`cli.lsp.hover`).
    pub fn hover(
        &mut self,
        projects: &dyn Projects,
        params: &HoverParams,
    ) -> Result<Option<Hover>, ResponseError> {
        let at = &params.text_document_position_params;
        let encoding = self.encoding;
        let found = self.resolve(projects, at)?;
        let text = &self.docs[&at.text_document.uri].text;
        found
            .map(|found| hover::hover(&found, &mut self.documentation, text, encoding))
            .transpose()
            .map_err(failed)
    }

    /// `textDocument/definition` (`cli.lsp.definition`).
    pub fn goto_definition(
        &mut self,
        projects: &dyn Projects,
        params: &GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>, ResponseError> {
        let at = &params.text_document_position_params;
        let Some(found) = self.resolve(projects, at)? else {
            return Ok(None);
        };
        let uri_of = self.uri_of(&at.text_document.uri);
        Ok(definition::definition(&found, self.encoding, &uri_of)
            .map(GotoDefinitionResponse::Scalar))
    }

    /// `textDocument/references` (`cli.lsp.references`).
    pub fn references(
        &mut self,
        projects: &dyn Projects,
        params: &ReferenceParams,
    ) -> Result<Option<Vec<Place>>, ResponseError> {
        let at = &params.text_document_position;
        let Some(doc) = self.docs.get(&at.text_document.uri) else {
            return Ok(None);
        };
        let Some(location) = doc.at.clone() else {
            return Ok(None);
        };
        let offset = Lines::new(&doc.text).offset(at.position, self.encoding);
        let offset = u32::try_from(offset).unwrap_or(u32::MAX);
        let open: Vec<(&str, &str)> = self
            .docs
            .values()
            .filter_map(|d| {
                let a = d.at.as_ref().filter(|a| a.root == location.root)?;
                Some((a.file.as_str(), d.text.as_str()))
            })
            .collect();
        let session = self.sessions.entry(location.root.clone()).or_default();
        let mut result = Ok(None);
        projects.load(&location.root, &mut |project| {
            result = project
                .and_then(|p| analysis::references(session, p, &open, &location.file, offset));
        });
        let uses = result.map_err(failed)?;
        let Some(uses) = uses else {
            return Ok(None);
        };
        let uri_of = self.uri_of(&at.text_document.uri);
        Ok(Some(references::references(
            &uses,
            params.context.include_declaration,
            self.encoding,
            &uri_of,
        )))
    }

    /// A file's URI, by its project path and absolute path, in the project
    /// of open document `uri`: an open document keeps the URI its client
    /// gave it.
    fn uri_of(&self, uri: &Uri) -> impl Fn(&str, Option<&str>) -> Option<Uri> + '_ {
        let root = self.docs[uri].at.as_ref().map(|a| a.root.clone());
        move |file: &str, path: Option<&str>| {
            self.docs
                .iter()
                .find(|(_, d)| {
                    d.at.as_ref()
                        .is_some_and(|a| Some(&a.root) == root.as_ref() && a.file == file)
                })
                .map(|(uri, _)| uri.clone())
                .or_else(|| Uri::from_file_path(path?))
        }
    }

    /// `textDocument/completion` (`cli.lsp.completion`): the items, each
    /// with the key [`Self::completion_resolve`] takes, which a transport
    /// carries in the item's `data`. The run's texts are kept for those
    /// keys until the next completion.
    pub fn completion(
        &mut self,
        projects: &dyn Projects,
        params: &CompletionParams,
    ) -> Result<Option<Vec<Offered>>, ResponseError> {
        let at = &params.text_document_position;
        let Some(doc) = self.docs.get(&at.text_document.uri) else {
            return Ok(None);
        };
        let Some(location) = doc.at.clone() else {
            return Ok(None);
        };
        let offset = Lines::new(&doc.text).offset(at.position, self.encoding);
        let offset = u32::try_from(offset).unwrap_or(u32::MAX);
        let open = self.open_in(&location.root);
        let session = self.sessions.entry(location.root.clone()).or_default();
        let mut result = Err(String::new());
        projects.load(&location.root, &mut |project| {
            result =
                project.and_then(|p| analysis::complete(session, p, &open, &location.file, offset));
        });
        let found = result.map_err(failed)?;
        let list = self.completed.0.wrapping_add(1);
        self.completed = (list, Some(found.texts));
        Ok(Some(completion::items(&found.candidates, list)))
    }

    /// `completionItem/resolve` (`cli.lsp.completion`): `item` with the
    /// documentation its hover shows, read from the declaration `key`
    /// names in the last completion's texts. Unchanged without a key, or
    /// with one from an earlier list. Cost: two parses of the
    /// declaration's file; no analysis.
    pub fn completion_resolve(
        &mut self,
        item: CompletionItem,
        key: Option<&ItemKey>,
    ) -> Result<CompletionItem, ResponseError> {
        let (list, texts) = &self.completed;
        let text = key
            .filter(|k| k.list == *list)
            .zip(texts.as_ref())
            .and_then(|(k, texts)| Some((k, texts.get(k.file as usize)?)));
        match (text, &mut self.documentation) {
            (Some((key, text)), Some(docs)) => {
                completion::resolve(item, key, docs, text).map_err(failed)
            }
            _ => Ok(item),
        }
    }

    /// The open documents of project `root`, by file, with their texts.
    fn open_in(&self, root: &str) -> Vec<(String, String)> {
        self.docs
            .values()
            .filter_map(|d| {
                let a = d.at.as_ref().filter(|a| a.root == root)?;
                Some((a.file.clone(), d.text.clone()))
            })
            .collect()
    }

    /// Runs the analysis for a position of an open document: `Ok(None)`
    /// for a document no project holds, or a position with no name that
    /// resolves.
    fn resolve(
        &mut self,
        projects: &dyn Projects,
        at: &TextDocumentPositionParams,
    ) -> Result<Option<Found>, ResponseError> {
        let Some(doc) = self.docs.get(&at.text_document.uri) else {
            return Ok(None);
        };
        let Some(location) = doc.at.clone() else {
            return Ok(None);
        };
        let offset = Lines::new(&doc.text).offset(at.position, self.encoding);
        let offset = u32::try_from(offset).unwrap_or(u32::MAX);
        let open: Vec<(&str, &str)> = self
            .docs
            .values()
            .filter_map(|d| {
                let a = d.at.as_ref().filter(|a| a.root == location.root)?;
                Some((a.file.as_str(), d.text.as_str()))
            })
            .collect();
        let session = self.sessions.entry(location.root.clone()).or_default();
        let mut result = Ok(None);
        projects.load(&location.root, &mut |project| {
            result =
                project.and_then(|p| analysis::resolve(session, p, &open, &location.file, offset));
        });
        result.map_err(failed)
    }
}
