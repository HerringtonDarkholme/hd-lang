//! Shared native std fixture loaded from the same manifest as the CLI.
use hd_project::{MemorySources, SourceSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

pub fn std_library() -> &'static hd_driver::StandardLibrary {
    static STD: OnceLock<hd_driver::StandardLibrary> = OnceLock::new();
    STD.get_or_init(|| {
        let (root, manifest) = std::env::var_os("HD_STD").map_or_else(
            || {
                (
                    PathBuf::from(hd_driver::DEV_STD_ROOT),
                    PathBuf::from(hd_driver::DEV_STD_MANIFEST),
                )
            },
            |path| {
                let root = PathBuf::from(path);
                let manifest = root.join(hd_deps::stdlib::MANIFEST);
                (root, manifest)
            },
        );
        let source = hd_deps::stdlib::StdSources::open(
            &root,
            &manifest,
            hd_driver::NATIVE_STD_HASH,
            "set HD_STD",
        )
        .expect("matching native std source fixture");
        hd_driver::StandardLibrary::new(Arc::new(source), hd_driver::NATIVE_STD_HASH)
    })
}

#[must_use]
pub fn std_sources() -> MemorySources {
    let std = std_library();
    let mut sources = MemorySources::default();
    for file in std.list() {
        let text = std.text(&file.path).expect("read std source fixture");
        sources.insert(&file.path, &text);
    }
    sources
}
