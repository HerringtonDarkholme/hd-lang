//! Read-cost check for the injected std, including cold skim publication.
use hd_base::{Hash128, SliceSort as _};
use hd_project::{MemorySources, SourceEntry, SourceSet};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

struct Input {
    extra: usize,
    reads: Arc<AtomicUsize>,
}

impl SourceSet for Input {
    fn list(&self) -> Vec<SourceEntry> {
        let mut entries = hd_testkit::std_library().list();
        entries.extend((0..self.extra).map(|i| SourceEntry {
            path: format!("unused_{i:04}.hd"),
            stamp: Hash128(0),
        }));
        entries.sort_stable_by(|a, b| a.path.cmp(&b.path));
        entries
    }
    fn precomputed_skim(&self, path: &str) -> Option<&[u8]> {
        if path.starts_with("unused_") {
            static EMPTY: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
            Some(EMPTY.get_or_init(|| hd_testkit::file_skim("")))
        } else {
            hd_testkit::std_library().precomputed_skim(path)
        }
    }
    fn read(&self, path: &str) -> Option<Arc<[u8]>> {
        self.text(path).map(|text| Arc::from(text.as_bytes()))
    }
    fn text(&self, path: &str) -> Option<Arc<str>> {
        if path.starts_with("unused_") {
            self.reads.fetch_add(1, Ordering::Relaxed);
            Some(Arc::from(""))
        } else {
            hd_testkit::std_library().text(path)
        }
    }
}

#[test]
fn cold_and_warm_builds_never_read_unreached_std_sources() {
    for extra in [100, 1000] {
        let reads = Arc::new(AtomicUsize::new(0));
        let std = hd_driver::StandardLibrary::new(
            Arc::new(Input {
                extra,
                reads: Arc::clone(&reads),
            }),
            Hash128(hd_driver::NATIVE_STD_HASH.0 ^ extra as u128),
        );
        let mut sources = MemorySources::default();
        sources.insert("main.hd", include_str!("stdlib_input.hd"));
        let store = hd_cache::MemoryStore::default();
        let host = hd_driver::Host::serial(&std, &sources, &store);
        for _ in 0..2 {
            let out = hd_driver::build(
                &host,
                "app",
                &hd_driver::Goal::Program {
                    entry: "main".to_owned(),
                },
            );
            assert!(!out.diags.has_errors(), "{}", out.render());
            assert!(out.wasm.is_some());
            assert_eq!(
                reads.load(Ordering::Relaxed),
                0,
                "unneeded reads at width {extra}"
            );
        }
    }
}

/// A build inside std, as a stage case of `@build: std` and a conformance case
/// of the package `std` are: it parses its own file, takes the facts of the
/// others from the set, and never reads one that nothing uses.
#[test]
fn builds_inside_std_never_read_unreached_std_sources() {
    let reads = Arc::new(AtomicUsize::new(0));
    let std = Input {
        extra: 1000,
        reads: Arc::clone(&reads),
    };
    let store = hd_cache::MemoryStore::default();
    let packages = hd_driver::Packages {
        std_leaf: Some("rt_tests/probe.hd"),
        ..hd_driver::Packages::default()
    };
    // The second text changes the leaf alone.
    for text in [
        include_str!("stdlib_input.hd"),
        concat!(include_str!("stdlib_input.hd"), "# Again.\n"),
    ] {
        let sources = hd_project::Overlay::new(&std, [("rt_tests/probe.hd", text)]);
        let out = hd_driver::build_packages(
            &hd_testkit::serial_host(&sources, &store),
            "std",
            &packages,
            &hd_driver::Goal::Program {
                entry: "rt_tests.probe".to_owned(),
            },
        );
        assert!(!out.diags.has_errors(), "{}", out.render());
        assert!(out.wasm.is_some());
        assert_eq!(reads.load(Ordering::Relaxed), 0, "unneeded reads");
    }
}
