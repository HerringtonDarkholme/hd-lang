//! `hd lsp` (`cli.lsp.*`): the language server on standard input and output.
//! The server is an hd program (`crate::editor`); this reads the client's bytes
//! for it, and loads projects from the disk as `hd check` loads them. Nothing
//! here runs for another command.
//!
//! A message is answered before the next is read, so a request reads every edit
//! sent before it.

use std::cell::RefCell;
use std::ffi::OsString;
use std::io::{ErrorKind, Read as _};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use hd_cache::{DeferredStore, Recent};
use hd_driver::Host;

use crate::editor::{Project, Projects, Server};
use crate::{Wall, disk, executor, fail};

/// `hd lsp [--stdio]`: serves standard input and output until `exit`, and exits
/// 0 after `shutdown`, else 1 (`cli.lsp.lifecycle.exit`).
pub(crate) fn command(args: &[OsString]) -> ExitCode {
    // `--stdio` names the one transport, as editor clients pass it.
    if let Some(arg) = args.iter().find(|a| *a != "--stdio") {
        return fail(&format!(
            "`hd lsp` has no option `{}`",
            arg.to_string_lossy()
        ));
    }
    let mut input = std::io::stdin().lock();
    let mut server = Server::new(DiskProjects::default(), std::io::stdout().lock());
    let mut buffer = vec![0; 64 << 10];
    let status = loop {
        let read = match input.read(&mut buffer) {
            Ok(read) => read,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            // A client that went away.
            Err(_) => 0,
        };
        match server.take(&buffer[..read]) {
            Ok(None) => {}
            Ok(Some(status)) => break ExitCode::from(status),
            Err(why) => break fail(&why),
        }
    };
    // Cache entries still being written reach the disk before the exit.
    crate::join_publishing();
    status
}

/// Projects on the disk: the package that holds a file under one of its
/// roots, or else the file alone as a single-file program
/// (`cli.package.no-root`), as `hd check FILE` chooses.
#[derive(Default)]
struct DiskProjects {
    /// The cache entries the last two requests read or wrote, so a request
    /// reads from memory what the one before read from disk.
    recent: Recent,
    /// The project loaded last.
    program: RefCell<Option<disk::Program>>,
}

/// A project key's two kinds.
const PACKAGE: &str = "package:";
const FILE: &str = "file:";

impl Projects for DiskProjects {
    fn locate(&self, path: &str) -> Option<(String, String)> {
        // A drive's path follows the URI's `/`.
        let path = Path::new(match path.strip_prefix('/') {
            Some(drive) if cfg!(windows) => drive,
            _ => path,
        });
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
                Some((
                    format!("{PACKAGE}{}", root.display()),
                    disk::listed_path(&root, &rel),
                ))
            }
            None => Some((
                format!("{FILE}{}", full.display()),
                full.file_name()?.to_string_lossy().into_owned(),
            )),
        }
    }

    fn load(&self, root: &str, run: &mut dyn FnMut(Result<Project<'_>, String>)) {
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
            run(Ok(Project {
                host: Host {
                    std: program.std,
                    render_tir: &[],
                    sources: &program.sources,
                    store: &recent,
                    clock: &clock,
                    executor: executor(),
                },
                package: &program.package,
                packages: program.packages(),
                problems: &program.problems,
            }));
        }
        self.recent.turn();
        // One run publishes at a time; this run read the last one's
        // entries from `recent`, so it waits for that publication only
        // now, after its work.
        crate::join_publishing();
        crate::publish_behind(store);
        *self.program.borrow_mut() = Some(program);
    }

    fn path_of(&self, file: &str) -> Option<String> {
        // A std file, as the driver names it, is under std's root.
        let full = if let Some(rest) = file.strip_prefix("<std>/") {
            crate::stdlib::root()?.join(rest)
        } else if file.starts_with('<') {
            return None;
        } else {
            self.program.borrow().as_ref()?.sources.disk_path(file)
        };
        full.is_absolute()
            .then(|| full.to_string_lossy().into_owned())
    }
}
