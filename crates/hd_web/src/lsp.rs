//! The playground editor's hover (`hd_lsp`, issue #3265): the server
//! `hd lsp` runs, over the playground's files in memory and the session's
//! std and store, inside the compiler Wasm the page already loads. The
//! worker asks through the wire's hover goal ([`crate::wire`]), and the
//! answer is `textDocument/hover`'s Markdown.
//!
//! The server is called with typed params, not JSON-RPC text: the wire
//! already carries the files and the position, and parsing and printing
//! the protocol's JSON would add about 113 KB to the compiler's gzip
//! download (2.95 MB to 3.07 MB, over its 3 MB cap).
//!
//! The files sit on a pretend disk under `/`: `src/main.hd` is
//! `file:///src/main.hd`. They are one package, analyzed as Check builds
//! it, so a hover after a Run reads the Run's checked modules from the
//! store.

use std::str::FromStr as _;

use hd_cache::MemoryStore;
use hd_driver::{Host, Packages, StandardLibrary};
use hd_lsp::types::{
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, HoverContents, HoverParams, Position,
    TextDocumentIdentifier, TextDocumentItem, TextDocumentPositionParams, Uri,
};
use hd_lsp::{Location, Project, Projects, Server};
use hd_project::{MemorySources, Root, SourceSet as _};

use crate::{PACKAGE, PIPELINE};

/// The key of the playground's one project.
const ROOT: &str = "/";

/// The editor's language server: the protocol state, which keeps the
/// project's analysis session, and the playground's files.
pub struct Worker {
    server: Server,
    files: MemorySources,
    /// One file outside the `src` layout, which builds as a single-file
    /// program, as Check builds it.
    single_file: bool,
    /// The one open document: the last file hovered.
    open: Option<Uri>,
}

impl Default for Worker {
    fn default() -> Self {
        Worker {
            server: Server::new(env!("CARGO_PKG_VERSION")),
            files: MemorySources::default(),
            single_file: false,
            open: None,
        }
    }
}

impl Worker {
    /// What the name at a 0-based `line` and UTF-16 `character` of `file`
    /// refers to, as Markdown (`cli.lsp.hover`), with `files` as the
    /// playground's files: `Ok(None)` at no name, `Err` when the project
    /// cannot load.
    ///
    /// Cost: one analysis, as one `hd lsp` hover's. The hovered file is the
    /// one open document, with its text from `files`, so no edit is ever
    /// out of date.
    pub fn hover(
        &mut self,
        std: &StandardLibrary,
        store: &MemoryStore,
        files: &[(String, String)],
        file: &str,
        (line, character): (u32, u32),
    ) -> Result<Option<String>, String> {
        self.files = MemorySources::default();
        for (path, text) in files {
            self.files.insert(path, text);
        }
        self.single_file = matches!(files, [(path, _)] if Root::of(path).0 == Root::Flat);
        let Some((_, text)) = files.iter().find(|(path, _)| path == file) else {
            return Ok(None);
        };
        let uri = Uri::from_str(&format!("file://{ROOT}{file}")).map_err(|e| e.to_string())?;
        let projects = WebProjects {
            std,
            store,
            sources: &self.files,
            single_file: self.single_file,
        };
        // Opening a document again replaces its text. The last file hovered
        // closes after, so the project keeps its session and what the last
        // analysis decoded.
        self.server.did_open(
            &projects,
            DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: uri.clone(),
                    language_id: "hd".to_owned(),
                    version: 0,
                    text: text.clone(),
                },
            },
        );
        if let Some(last) = self.open.replace(uri.clone()).filter(|last| *last != uri) {
            self.server.did_close(&DidCloseTextDocumentParams {
                text_document: TextDocumentIdentifier { uri: last },
            });
        }
        let params = HoverParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri },
                position: Position { line, character },
            },
            work_done_progress_params: hd_lsp::types::WorkDoneProgressParams::default(),
        };
        let hover = self
            .server
            .hover(&projects, &params)
            .map_err(|e| e.message)?;
        Ok(hover.and_then(|h| match h.contents {
            HoverContents::Markup(m) => Some(m.value),
            _ => None,
        }))
    }
}

/// The playground's one package, for one request.
struct WebProjects<'a> {
    std: &'a StandardLibrary,
    store: &'a MemoryStore,
    sources: &'a MemorySources,
    single_file: bool,
}

impl Projects for WebProjects<'_> {
    fn locate(&self, path: &str) -> Option<Location> {
        let file = path.strip_prefix(ROOT)?;
        let hd = std::path::Path::new(file)
            .extension()
            .is_some_and(|x| x == "hd");
        hd.then(|| Location {
            root: ROOT.to_owned(),
            file: file.to_owned(),
        })
    }

    fn load(&self, root: &str, run: &mut dyn FnMut(Result<Project<'_>, String>)) {
        if root != ROOT {
            return run(Err(format!("no project at {root}")));
        }
        // Std's files have no path on the pretend disk.
        let path_of = |file: &str| self.sources.read(file).map(|_| format!("{ROOT}{file}"));
        run(Ok(Project {
            host: Host::serial(self.std, self.sources, self.store),
            package: PACKAGE,
            packages: Packages {
                single_file: self.single_file,
                target: PIPELINE.0,
                level: PIPELINE.1,
                ..Packages::default()
            },
            problems: Vec::new(),
            path_of: &path_of,
        }));
    }
}
