//! What several test modules share: a one-file program build.

use hd_cache::MemoryStore;
use hd_driver::{Goal, Packages, build_packages};
use hd_project::MemorySources;

/// Builds the program `text` as `app` into `store` with `packages`, on a
/// pool of `jobs` threads, or serially for `None`.
pub fn build_on(
    store: &MemoryStore,
    text: &str,
    packages: &Packages<'_>,
    jobs: Option<usize>,
) -> hd_driver::Output {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", text);
    let mut host = hd_testkit::serial_host(&sources, store);
    if let Some(jobs) = jobs {
        host.executor = hd_driver::Executor::Pool(jobs);
    }
    let out = build_packages(
        &host,
        "app",
        packages,
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    out
}
