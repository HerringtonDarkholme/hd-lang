//! What the server declares in its `initialize` result. Each stage turns
//! on its providers
//! here, so the declaration and the handlers stay in step.

use ls_types::{
    CompletionOptions, HoverProviderCapability, InitializeParams, InitializeResult, OneOf,
    ServerCapabilities, ServerInfo, TextDocumentSyncCapability, TextDocumentSyncKind,
    TextDocumentSyncOptions,
};

use crate::text::Encoding;

/// The encoding the server takes from a client's `initialize` parameters.
#[must_use]
pub fn encoding(params: &InitializeParams) -> Encoding {
    let offered = params
        .capabilities
        .general
        .as_ref()
        .and_then(|g| g.position_encodings.as_deref())
        .unwrap_or(&[]);
    Encoding::choose(offered)
}

/// The server's capabilities for a session in `encoding`: incremental text
/// sync, hover, definition, references, completion, and formatting when it
/// `formats`.
#[must_use]
pub fn server_capabilities(encoding: Encoding, formats: bool) -> ServerCapabilities {
    ServerCapabilities {
        position_encoding: Some(encoding.kind()),
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::INCREMENTAL),
                ..TextDocumentSyncOptions::default()
            },
        )),
        document_formatting_provider: Some(OneOf::Left(formats)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".to_owned()]),
            resolve_provider: Some(true),
            ..CompletionOptions::default()
        }),
        ..ServerCapabilities::default()
    }
}

/// The whole `initialize` result, with `serverInfo` naming `hd` and
/// `version`, the version `hd --version` prints.
#[must_use]
pub fn initialize_result(encoding: Encoding, formats: bool, version: &str) -> InitializeResult {
    InitializeResult {
        capabilities: server_capabilities(encoding, formats),
        server_info: Some(ServerInfo {
            name: "hd".to_owned(),
            version: Some(version.to_owned()),
        }),
        ..InitializeResult::default()
    }
}
