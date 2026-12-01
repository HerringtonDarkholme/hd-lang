//! Native installation layout. Program loading resolves std once, before a
//! driver Host can be constructed; help/version never load a Program.
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

struct Installed {
    library: hd_driver::StandardLibrary,
    source: hd_deps::stdlib::StdSources,
}

static STD: OnceLock<Result<Installed, String>> = OnceLock::new();

fn installed() -> Result<&'static Installed, String> {
    STD.get_or_init(|| {
        let (root, manifest) = if let Some(path) = std::env::var_os("HD_STD") {
            let root = PathBuf::from(path);
            let manifest = root.join(hd_deps::stdlib::MANIFEST);
            (root, manifest)
        } else if cfg!(all(feature = "dist", not(debug_assertions), not(test))) {
            let executable = std::env::current_exe().map_err(|error| error.to_string())?;
            let parent = executable
                .parent()
                .ok_or_else(|| "cannot locate hd installation directory".to_owned())?;
            let root = parent.join("lib/std");
            let manifest = root.join(hd_deps::stdlib::MANIFEST);
            (root, manifest)
        } else {
            (
                PathBuf::from(hd_driver::DEV_STD_ROOT),
                PathBuf::from(hd_driver::DEV_STD_MANIFEST),
            )
        };
        let source =
            hd_deps::stdlib::StdSources::open(&root, &manifest, hd_driver::NATIVE_STD_HASH)?;
        let library =
            hd_driver::StandardLibrary::new(Arc::new(source.clone()), hd_driver::NATIVE_STD_HASH);
        Ok(Installed { library, source })
    })
    .as_ref()
    .map_err(Clone::clone)
}

pub fn library() -> Result<&'static hd_driver::StandardLibrary, String> {
    installed().map(|std| &std.library)
}

pub fn errors() -> Vec<String> {
    STD.get()
        .and_then(|value| value.as_ref().ok())
        .map_or_else(Vec::new, |std| std.source.errors())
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
