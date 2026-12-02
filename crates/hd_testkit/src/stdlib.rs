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

/// The property engine's module (`std.testing.engine`), which a test
/// harness runs property cases with: built once per process.
#[must_use]
pub fn engine_wasm() -> &'static [u8] {
    static ENGINE: OnceLock<Arc<[u8]>> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let store = hd_cache::MemoryStore::default();
        let none = MemorySources::default();
        let host = hd_driver::Host {
            std: std_library(),
            render_tir: &[],
            sources: &none,
            store: &store,
            clock: &hd_driver::NoClock,
            executor: hd_driver::Executor::Serial(hd_sched::SerialOrder::Priority),
        };
        hd_driver::engine_wasm(&host).expect("the property engine builds")
    })
}

/// [`engine_wasm`] in a file, for a Node host's `HD_TEST_ENGINE`: named by
/// its bytes' hash in the temporary directory, so every test process of
/// one build shares one file, written once through a rename.
#[must_use]
pub fn engine_file() -> &'static std::path::Path {
    static FILE: OnceLock<PathBuf> = OnceLock::new();
    FILE.get_or_init(|| {
        use std::hash::{Hash, Hasher};
        let bytes = engine_wasm();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut hasher);
        let dir = std::env::temp_dir();
        let path = dir.join(format!("hd-test-engine-{:016x}.wasm", hasher.finish()));
        if !path.exists() {
            let partial = dir.join(format!("hd-test-engine-{}.partial", std::process::id()));
            std::fs::write(&partial, bytes).expect("write the property engine");
            std::fs::rename(&partial, &path).expect("place the property engine");
        }
        path
    })
}
