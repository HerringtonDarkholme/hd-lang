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
            size: 0,
            stamp: Some(Hash128(0)),
        }));
        entries.sort_stable_by(|a, b| a.path.cmp(&b.path));
        entries
    }
    fn precomputed_skim(&self, path: &str) -> Option<Arc<hd_project::file_skim::FileSkim>> {
        if path.starts_with("unused_") {
            static EMPTY: std::sync::OnceLock<Arc<hd_project::file_skim::FileSkim>> =
                std::sync::OnceLock::new();
            Some(Arc::clone(EMPTY.get_or_init(|| {
                Arc::new(hd_project::file_skim::FileSkim::of(""))
            })))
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
        let host = hd_driver::Host {
            std: &std,
            render_tir: &[],
            sources: &sources,
            store: &store,
            clock: &hd_driver::NoClock,
            executor: hd_driver::Executor::Serial(hd_sched::SerialOrder::Priority),
        };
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
