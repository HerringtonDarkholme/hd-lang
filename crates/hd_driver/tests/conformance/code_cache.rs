//! The native engine's code cache.

use std::path::PathBuf;

/// The code cache over `$HD_CACHE/obj` when `HD_CACHE` is set
/// (`docs/compiler/engines-and-test-runner.md` §18.2): a later run with the
/// same cache takes this run's machine code.
pub fn open() -> Option<hd_host::CodeCache> {
    let dir = PathBuf::from(std::env::var_os("HD_CACHE")?);
    hd_host::install_code_cache(hd_cache::LooseStore::new(dir.join("obj")))
}

/// What the code cache did, for the runtime report.
pub fn line() -> String {
    let stats = hd_host::code_cache_stats();
    format!(
        "code cache: {} functions reused, {} compiled",
        stats.hits, stats.compiled
    )
}
