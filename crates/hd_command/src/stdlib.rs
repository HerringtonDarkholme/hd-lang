//! Native installation layout. Program loading resolves std once, before a
//! driver Host can be constructed; help/version never load a Program.
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

struct Installed {
    library: hd_driver::StandardLibrary,
    source: hd_project::deps::stdlib::StdSources,
}

static STD: OnceLock<Result<Installed, String>> = OnceLock::new();

/// The tree `cargo install hd-lang` wrote (`crates/hd-lang/build.rs`).
static CARGO_INSTALLED: OnceLock<PathBuf> = OnceLock::new();

/// Names the std tree a `cargo install` build wrote, before any command runs.
pub fn use_installed_std(root: &str) {
    let _ = CARGO_INSTALLED.set(PathBuf::from(root));
}

/// Where std is, and what to do when it is not.
pub(crate) struct Place {
    pub(crate) root: PathBuf,
    pub(crate) manifest: PathBuf,
    pub(crate) remedy: &'static str,
}

/// `HD_STD`, then `lib/std` beside a shipped executable, then the tree
/// `cargo install` wrote; otherwise the checkout's. Only the first that
/// applies is opened: a bad tree is an error, never a fallback.
pub(crate) fn place() -> Result<Place, String> {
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
            let manifest = root.join(hd_project::deps::stdlib::MANIFEST);
            (root, manifest)
        }
        None => (
            PathBuf::from(hd_driver::DEV_STD_ROOT),
            PathBuf::from(hd_driver::DEV_STD_MANIFEST),
        ),
    };
    Ok(Place {
        root,
        manifest,
        remedy,
    })
}

fn installed() -> Result<&'static Installed, String> {
    STD.get_or_init(|| {
        let Place {
            root,
            manifest,
            remedy,
        } = place()?;
        let source = hd_project::deps::stdlib::StdSources::open(
            &root,
            &manifest,
            hd_driver::NATIVE_STD_HASH,
            env!("CARGO_PKG_VERSION"),
            remedy,
        )?;
        let library =
            hd_driver::StandardLibrary::new(Arc::new(source.clone()), hd_driver::NATIVE_STD_HASH);
        Ok(Installed { library, source })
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
