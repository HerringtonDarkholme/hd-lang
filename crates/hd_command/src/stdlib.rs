//! Native installation layout. Program loading resolves std once, before a
//! driver Host can be constructed; help/version never load a Program.
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

struct Installed {
    library: hd_driver::StandardLibrary,
    source: hd_deps::stdlib::StdSources,
    /// std's documentation includes (`cli.doc.include.std`), read on a
    /// rendered page's first use and never by a check.
    docs: std::sync::Mutex<crate::doc_include::Cache>,
}

static STD: OnceLock<Result<Installed, String>> = OnceLock::new();

/// The tree `cargo install hd-lang` wrote (`crates/hd-lang/build.rs`).
static CARGO_INSTALLED: OnceLock<PathBuf> = OnceLock::new();

/// Names the std tree a `cargo install` build wrote, before any command runs.
pub fn use_installed_std(root: &str) {
    let _ = CARGO_INSTALLED.set(PathBuf::from(root));
}

/// `HD_STD`, then `lib/std` beside a shipped executable, then the tree
/// `cargo install` wrote; otherwise the checkout's. Only the first that
/// applies is opened: a bad tree is an error, never a fallback.
fn installed() -> Result<&'static Installed, String> {
    STD.get_or_init(|| {
        let mut remedy = "install a complete hd release or set HD_STD";
        let mut root = std::env::var_os("HD_STD").map(PathBuf::from);
        if root.is_none() && cfg!(all(feature = "dist", not(debug_assertions), not(test))) {
            let executable = std::env::current_exe().map_err(|error| error.to_string())?;
            let parent = executable
                .parent()
                .ok_or_else(|| "cannot locate hd installation directory".to_owned())?;
            let beside = parent.join("lib/std");
            // A cargo-installed `hd` sits in a shared bin directory, with no tree.
            if CARGO_INSTALLED.get().is_none() || beside.is_dir() {
                root = Some(beside);
            }
        }
        if root.is_none()
            && let Some(cargo) = CARGO_INSTALLED.get()
        {
            remedy = "reinstall with `cargo install --force hd-lang`, or set HD_STD";
            root = Some(cargo.clone());
        }
        let (root, manifest) = match root {
            Some(root) => {
                let manifest = root.join(hd_deps::stdlib::MANIFEST);
                (root, manifest)
            }
            None => (
                PathBuf::from(hd_driver::DEV_STD_ROOT),
                PathBuf::from(hd_driver::DEV_STD_MANIFEST),
            ),
        };
        let source = hd_deps::stdlib::StdSources::open(
            &root,
            &manifest,
            hd_driver::NATIVE_STD_HASH,
            env!("CARGO_PKG_VERSION"),
            remedy,
        )?;
        let library =
            hd_driver::StandardLibrary::new(Arc::new(source.clone()), hd_driver::NATIVE_STD_HASH);
        let docs = std::sync::Mutex::new(crate::doc_include::Cache::std(&root, source.clone()));
        Ok(Installed {
            library,
            source,
            docs,
        })
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// The directory std's sources are read from, for an editor to open a
/// std declaration (`hd lsp`).
pub fn root() -> Option<&'static std::path::Path> {
    installed().ok().map(|i| i.source.root())
}

pub fn library() -> Result<&'static hd_driver::StandardLibrary, String> {
    installed().map(|std| &std.library)
}

/// A std documentation text with each include line replaced by its file
/// (`cli.doc.include.std`), the view every std page and summary renders.
/// cost: one line scan; each included file is read and verified once per
/// process, on its first rendered use.
pub(crate) fn documentation(text: &str) -> String {
    match installed() {
        Ok(std) => std.docs.lock().map_or_else(
            |_| text.to_owned(),
            |mut docs| docs.documentation_reading(text),
        ),
        Err(_) => text.to_owned(),
    }
}

/// A std source with each include line replaced by its file's lines as
/// `##` lines (`cli.doc.include.std`), the text its doc tests are read
/// from. `None` when std is not installed or an include does not read.
/// cost: one lexing of `text`; each included file is read once per process.
pub(crate) fn source_documentation(file: &str, text: &str) -> Option<String> {
    let std = installed().ok()?;
    let mut docs = std.docs.lock().ok()?;
    docs.expand_at_root(file, text).map(|e| e.text.clone())
}

pub fn errors() -> Vec<String> {
    STD.get()
        .and_then(|value| value.as_ref().ok())
        .map_or_else(Vec::new, |std| std.source.unreported_errors())
}

/// Cache only facts whose declared std identity still describes their inputs.
/// Ordinary language diagnostics remain cacheable; failed input reads do not.
pub fn inputs_valid() -> bool {
    match STD.get() {
        None => true,
        Some(Ok(installed)) => !installed.source.has_read_errors(),
        Some(Err(_)) => false,
    }
}
