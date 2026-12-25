//! `hd lsp` (`cli.lsp.*`): the language server's stdio transport. Framing
//! and JSON-RPC dispatch are tower-lsp-server's; each message goes to the
//! `hd_lsp` core under one lock, and projects load from the disk as
//! `hd check` loads them. Nothing here runs for another command.
//!
//! Messages reach the core one at a time, in the order they came
//! (concurrency level 1), so a request reads every edit sent before it. A
//! request that analyzes runs on a blocking thread, which leaves the
//! runtime free to read the next messages meanwhile.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use hd_cache::{DeferredStore, Recent};
use hd_driver::Host;
use hd_lsp::handlers::completion::ItemKey;
use hd_lsp::types::{
    CompletionItem, CompletionParams, CompletionResponse, DidChangeTextDocumentParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DocumentFormattingParams,
    GotoDefinitionParams, GotoDefinitionResponse, Hover, HoverParams, InitializeParams,
    InitializeResult, InitializedParams, Location as Place, ReferenceParams, TextEdit,
};
use hd_lsp::{Location, Project, Projects, ResponseError, Server};
use tower_lsp_server::jsonrpc::{Error, ErrorCode, Result};
use tower_lsp_server::{LanguageServer, LspService};

use crate::doc_stage::Documentation;
use crate::formatter::{Formatter, Refused};
use crate::{Wall, disk, executor, fail};

/// `hd lsp [--stdio]`: serves standard input and output until `exit`, on a
/// current-thread tokio runtime, and exits 0 after `shutdown`, else 1
/// (`cli.lsp.lifecycle.exit`).
pub(crate) fn command(args: &[OsString]) -> ExitCode {
    // `--stdio` names the one transport, as editor clients pass it.
    if let Some(arg) = args.iter().find(|a| *a != "--stdio") {
        return fail(&format!(
            "`hd lsp` has no option `{}`",
            arg.to_string_lossy()
        ));
    }
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => return fail(&format!("cannot start the language server: {e}")),
    };
    let mut formatter = Formatter::default();
    let core = Server::new(disk::TOOLCHAIN).with_formatter(Box::new(move |text| {
        formatter.format(text).map_err(|refused| match refused {
            Refused::Syntax(diags) => diags
                .into_iter()
                .next()
                .map_or_else(|| "syntax error".to_owned(), |d| d.message),
            Refused::Stage(why) => why,
        })
    }));
    let core = core.with_documentation(Documentation::default().entries());
    let core = Arc::new(Mutex::new(core));
    let shared = Arc::clone(&core);
    runtime.block_on(async move {
        let projects = Arc::new(DiskProjects::default());
        let (service, socket) = LspService::new(move |_| Backend {
            core: shared,
            projects,
        });
        tower_lsp_server::Server::new(tokio::io::stdin(), tokio::io::stdout(), socket)
            .concurrency_level(1)
            .serve(service)
            .await;
    });
    // Cache entries still being written reach the disk before the exit.
    crate::join_publishing();
    let shut_down = lock(&core).shut_down();
    ExitCode::from(u8::from(!shut_down))
}

/// The core's lock. A handler that panicked leaves state the next message
/// can still read.
fn lock(core: &Mutex<Server>) -> MutexGuard<'_, Server> {
    core.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The tower-lsp-server service over the core.
struct Backend {
    core: Arc<Mutex<Server>>,
    projects: Arc<DiskProjects>,
}

impl Backend {
    /// Runs `request` on the core on a blocking thread: it may run the
    /// driver.
    async fn analyze<T: Send + 'static>(
        &self,
        request: impl FnOnce(&mut Server, &DiskProjects) -> std::result::Result<T, ResponseError>
        + Send
        + 'static,
    ) -> Result<T> {
        let core = Arc::clone(&self.core);
        let projects = Arc::clone(&self.projects);
        tokio::task::spawn_blocking(move || request(&mut lock(&core), &projects))
            .await
            .map_err(|e| Error {
                code: ErrorCode::InternalError,
                message: format!("the request failed: {e}").into(),
                data: None,
            })?
            .map_err(rpc_error)
    }
}

impl LanguageServer for Backend {
    #[allow(
        clippy::unused_async_trait_impl,
        reason = "the trait's methods are async"
    )]
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        lock(&self.core).initialize(&params).map_err(rpc_error)
    }

    async fn initialized(&self, _: InitializedParams) {}

    #[allow(
        clippy::unused_async_trait_impl,
        reason = "the trait's methods are async"
    )]
    async fn shutdown(&self) -> Result<()> {
        lock(&self.core).shutdown();
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        lock(&self.core).did_open(&*self.projects, params);
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        lock(&self.core).did_change(params);
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        lock(&self.core).did_close(&params);
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        self.analyze(move |core, _| core.formatting(&params)).await
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        self.analyze(move |core, projects| core.hover(projects, &params))
            .await
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let offered = self
            .analyze(move |core, projects| core.completion(projects, &params))
            .await?;
        Ok(offered.map(|offered| {
            CompletionResponse::Array(
                offered
                    .into_iter()
                    .map(|o| CompletionItem {
                        data: o.key.map(|k| serde_json::json!(k.words())),
                        ..o.item
                    })
                    .collect(),
            )
        }))
    }

    /// `completionItem/resolve`: the item's `data` is its key's words.
    async fn completion_resolve(&self, item: CompletionItem) -> Result<CompletionItem> {
        let key = item
            .data
            .as_ref()
            .and_then(|d| serde_json::from_value::<Vec<u32>>(d.clone()).ok())
            .and_then(|words| ItemKey::from_words(&words));
        self.analyze(move |core, _| core.completion_resolve(item, key.as_ref()))
            .await
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        self.analyze(move |core, projects| core.goto_definition(projects, &params))
            .await
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Place>>> {
        self.analyze(move |core, projects| core.references(projects, &params))
            .await
    }
}

/// A core error as tower-lsp-server's.
fn rpc_error(e: ResponseError) -> Error {
    Error {
        code: ErrorCode::from(e.code),
        message: e.message.into(),
        data: None,
    }
}

/// Projects on the disk: the package that holds a file under one of its
/// roots, or else the file alone as a single-file program
/// (`cli.package.no-root`), as `hd check FILE` chooses.
#[derive(Default)]
struct DiskProjects {
    /// The cache entries the last two requests read or wrote, so a request
    /// reads from memory what the one before read from disk.
    recent: Recent,
}

/// A project key's two kinds.
const PACKAGE: &str = "package:";
const FILE: &str = "file:";

impl Projects for DiskProjects {
    fn locate(&self, path: &str) -> Option<Location> {
        let path = Path::new(path);
        if path.extension().is_none_or(|x| x != "hd") {
            return None;
        }
        // A new document may not be on the disk yet: its directory is.
        let full = match hd_run::canonicalize(path) {
            Ok(full) => full,
            Err(_) => hd_run::canonicalize(path.parent()?)
                .ok()?
                .join(path.file_name()?),
        };
        let dir = full.parent()?;
        match disk::package_root(dir).filter(|root| disk::under_root(root, &full)) {
            Some(root) => {
                let rel = full
                    .strip_prefix(&root)
                    .ok()?
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                Some(Location {
                    file: disk::listed_path(&root, &rel),
                    root: format!("{PACKAGE}{}", root.display()),
                })
            }
            None => Some(Location {
                file: full.file_name()?.to_string_lossy().into_owned(),
                root: format!("{FILE}{}", full.display()),
            }),
        }
    }

    fn load(&self, root: &str, run: &mut dyn FnMut(std::result::Result<Project<'_>, String>)) {
        let program = if let Some(dir) = root.strip_prefix(PACKAGE) {
            disk::load_package(Path::new(dir), "main")
        } else if let Some(file) = root.strip_prefix(FILE) {
            disk::load_file(Path::new(file))
        } else {
            Err(format!("no project `{root}`"))
        };
        let program = match program {
            Ok(program) => program,
            Err(e) => return run(Err(e)),
        };
        // Report first, then publish (`crates/hd_cache/DESIGN.md` §5.4):
        // the entries reach the disk on a thread of their own.
        let store = DeferredStore::new(crate::disk_store());
        {
            let recent = self.recent.over(&store);
            let clock = Wall(Instant::now());
            let sources = &program.sources;
            let path_of = |p: &str| -> Option<String> {
                // A std file, as the driver names it, is under std's root.
                if let Some(rest) = p.strip_prefix("<std>/") {
                    let full = crate::stdlib::root()?.join(rest);
                    return full
                        .is_absolute()
                        .then(|| full.to_string_lossy().into_owned());
                }
                let full: PathBuf = sources.disk_path(p);
                (!p.starts_with('<') && full.is_absolute())
                    .then(|| full.to_string_lossy().into_owned())
            };
            run(Ok(Project {
                host: Host {
                    std: program.std,
                    render_tir: &[],
                    sources,
                    store: &recent,
                    clock: &clock,
                    executor: executor(),
                },
                package: &program.package,
                packages: program.packages(),
                problems: program.problems.clone(),
                path_of: &path_of,
            }));
        }
        self.recent.turn();
        // One run publishes at a time; this run read the last one's
        // entries from `recent`, so it waits for that publication only
        // now, after its work.
        crate::join_publishing();
        crate::publish_behind(store);
    }
}
