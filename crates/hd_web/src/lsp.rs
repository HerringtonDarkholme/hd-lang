//! The playground worker's language server (`hd_lsp`, issue #3265): the
//! same core `hd lsp` runs, over the playground's files in memory and the
//! session's memory store, inside the compiler Wasm the page already loads.
//! The worker posts each JSON-RPC message's text and gets the replies'
//! texts back (`hd_lsp::dispatch`). A later stage exports it, measured
//! against the web compiler's gzip size cap.
#![allow(
    dead_code,
    unused_variables,
    reason = "#3265 skeleton: bodies are todo!()"
)]

use hd_cache::MemoryStore;
use hd_lsp::{Location, Project, Projects, Server};
use hd_project::MemorySources;

/// One worker's language server.
pub struct Worker {
    server: Server,
    projects: WebProjects,
}

impl Worker {
    /// A server that reports `version` as its own, over the playground's
    /// files, empty until the page sends them (`set_files`).
    #[must_use]
    pub fn new(version: &str) -> Self {
        todo!()
    }

    /// Replaces the playground's files on the pretend disk under `/`: what
    /// an editor tab has not opened reads from here.
    pub fn set_files(&mut self, files: &[(&str, &str)]) {
        todo!()
    }

    /// Handles one message's JSON text; returns the replies' texts.
    pub fn message(&mut self, json: &str) -> Vec<String> {
        todo!()
    }

    /// With no message waiting: analyzes the edits and returns the
    /// notifications' texts.
    pub fn idle(&mut self) -> Vec<String> {
        todo!()
    }
}

/// The playground's one package: every file under `/`, in memory.
struct WebProjects {
    sources: MemorySources,
    store: MemoryStore,
}

impl Projects for WebProjects {
    fn locate(&self, path: &str) -> Option<Location> {
        todo!()
    }

    fn load(&self, root: &str, run: &mut dyn FnMut(Result<Project<'_>, String>)) {
        todo!()
    }
}
