//! Native installation layout. Program loading resolves std once, before a
//! driver Host can be constructed; help/version never load a Program.
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

struct Installed {
    library: hd_driver::StandardLibrary,
    source: hd_project::deps::stdlib::StdSources,
    listed: Vec<hd_project::SourceEntry>,
    pkg_wire: Arc<[u8]>,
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

/// Shared installation layout resolver for `lib/std` and `lib/stages`:
/// env override (`HD_STD`/`HD_STAGES`), then `lib/<subdir>` beside a shipped
/// executable, then `cargo_installed`, else `None` (checkout default).
/// Returns `(dir, remedy, shipped_version_required)`.
pub(crate) fn resolve_installed(
    env_var: &str,
    subdir: &str,
    cargo_installed: Option<&std::path::Path>,
    release_remedy: &'static str,
    cargo_remedy: &'static str,
) -> Result<Option<(PathBuf, &'static str, bool)>, String> {
    if let Some(root) = std::env::var_os(env_var).filter(|d| !d.is_empty()) {
        return Ok(Some((PathBuf::from(root), release_remedy, false)));
    }
    if cfg!(all(feature = "dist", not(debug_assertions), not(test))) {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let parent = executable
            .parent()
            .ok_or_else(|| "cannot locate hd installation directory".to_owned())?;
        let beside = parent.join(subdir);
        if cargo_installed.is_none() || beside.is_dir() {
            return Ok(Some((beside, release_remedy, true)));
        }
    }
    if let Some(cargo) = cargo_installed {
        return Ok(Some((cargo.to_owned(), cargo_remedy, true)));
    }
    Ok(None)
}

/// `HD_STD`, then `lib/std` beside a shipped executable, then the tree
/// `cargo install` wrote; otherwise the checkout's. Only the first that
/// applies is opened: a bad tree is an error, never a fallback.
pub(crate) fn place() -> Result<Place, String> {
    let found = resolve_installed(
        "HD_STD",
        "lib/std",
        CARGO_INSTALLED.get().map(PathBuf::as_path),
        "install a complete hd release or set HD_STD",
        "reinstall with `cargo install --force hd-lang`, or set HD_STD",
    )?;
    let (root, manifest, remedy) = match found {
        Some((root, remedy, _)) => {
            let manifest = root.join(hd_project::deps::stdlib::MANIFEST);
            (root, manifest, remedy)
        }
        None => (
            PathBuf::from(hd_driver::DEV_STD_ROOT),
            PathBuf::from(hd_driver::DEV_STD_MANIFEST),
            "install a complete hd release or set HD_STD",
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
        let listed = hd_project::SourceSet::list(&library);
        let mut w = hd_base::wire::Writer::default();
        w.str("std");
        w.str("std");
        w.u8(0);
        w.u32(0);
        w.u32(0);
        w.u32(0);
        w.len_of(&listed);
        for e in &listed {
            w.str(&e.path);
        }
        for e in &listed {
            w.hash(e.stamp);
        }
        w.u8(u8::from(
            hd_project::SourceSet::identity(&library).is_some(),
        ));
        w.u8(0);
        Ok(Installed {
            library,
            source,
            listed,
            pkg_wire: Arc::from(w.bytes),
        })
    })
    .as_ref()
    .map_err(Clone::clone)
}

pub fn library() -> Result<&'static hd_driver::StandardLibrary, String> {
    installed().map(|std| &std.library)
}

pub(crate) fn listed() -> Result<&'static [hd_project::SourceEntry], String> {
    installed().map(|std| std.listed.as_slice())
}

pub(crate) fn pkg_wire() -> Result<Arc<[u8]>, String> {
    installed().map(|std| Arc::clone(&std.pkg_wire))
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
