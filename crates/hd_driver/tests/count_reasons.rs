//! The count operations that a release build of each audited benchmark holds, by
//! reason (#1399, #1362), for the gate of `tools/src/conservative_site_files.hd`,
//! which runs this and reads what it writes to the folder `HD_CORPUS_OUT`:
//!
//! - `digests.tsv`: each benchmark, and a digest of its module or why it has none;
//! - `reasons.tsv`: the operations of the bodies of `app`, of `std` and of the
//!   `runtime`, by reason and action;
//! - `operations.tsv`: each operation, for a reader who asks where one is.
//!
//! Cost: two builds of each benchmark, on `RUST_TEST_THREADS` threads.

use std::collections::BTreeMap;
use std::path::Path;

use hd_base::SliceSort as _;
use hd_cache::MemoryStore;
use hd_driver::{BuildProfile, Goal, OptLevel, Output, Packages, build_packages};
use hd_project::MemorySources;

/// How many operations there are of a side, a reason and an action.
type Tally = BTreeMap<(&'static str, String, &'static str), usize>;

/// What the builds of some benchmarks hold.
#[derive(Default)]
struct Found {
    tally: Tally,
    digests: Vec<String>,
    operations: Vec<String>,
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn build(store: &MemoryStore, sources: &MemorySources, origins: bool) -> Output {
    let packages = Packages {
        build_profile: BuildProfile::Release,
        level: OptLevel::Optimized,
        instruction_origins: origins,
        ..Packages::default()
    };
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let host = hd_testkit::serial_host(sources, store);
    build_packages(&host, "app", &packages, &goal)
}

impl Found {
    fn add(&mut self, store: &MemoryStore, name: &str, sources: &MemorySources) {
        let plain = build(store, sources, false);
        let Some(wasm) = plain.wasm.as_ref().filter(|_| !plain.diags.has_errors()) else {
            self.digests.push(format!("bench\t{name}\tskipped"));
            return;
        };
        let digest = fnv(wasm);
        self.digests.push(format!("bench\t{name}\t{digest:016x}"));
        let mapped = build(store, sources, true);
        assert!(!mapped.diags.has_errors(), "{name}: {}", mapped.render());
        for f in &mapped.instruction_origins {
            let item = f.item.as_deref().unwrap_or(&f.name);
            let side = match &f.item {
                None => "runtime",
                Some(item) if item.starts_with("std/") => "std",
                Some(_) => "app",
            };
            let args = f.type_args.join(", ");
            for c in &f.counts {
                let action = c.action.name();
                let key = (side, c.reason.to_string(), action);
                *self.tally.entry(key).or_default() += 1;
                let origin = c.origin.map_or_else(|| "-".into(), |at| at.to_string());
                self.operations.push(format!(
                    "{name}\t{side}\t{item}\t{}\t{args}\t{}\t{origin}\t{action}\t{}\t{}",
                    f.name, c.offset, c.subject, c.reason,
                ));
            }
        }
    }
}

#[test]
#[ignore = "the conservative-site gate runs it"]
fn count_reasons() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut benchmarks = Vec::new();
    for case in hd_testkit::benchmark_cases(&root)? {
        if case.audit {
            let sources = hd_testkit::benchmark_sources(&root.join(&case.hd))?;
            benchmarks.push((case.hd.to_string_lossy().into_owned(), sources));
        }
    }
    let threads = std::env::var("RUST_TEST_THREADS").ok();
    let threads = threads.and_then(|n| n.parse().ok()).unwrap_or(2_usize);
    let parts: Vec<Found> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads.max(1))
            .map(|first| {
                let benchmarks = &benchmarks;
                scope.spawn(move || {
                    let (store, mut found) = (MemoryStore::default(), Found::default());
                    for (name, sources) in benchmarks.iter().skip(first).step_by(threads.max(1)) {
                        found.add(&store, name, sources);
                    }
                    found
                })
            })
            .collect();
        let joined = workers.into_iter().map(|w| w.join().expect("a worker"));
        joined.collect()
    });
    let mut all = Found::default();
    for part in parts {
        for (key, n) in part.tally {
            *all.tally.entry(key).or_default() += n;
        }
        all.digests.extend(part.digests);
        all.operations.extend(part.operations);
    }
    all.digests.sort_stable();
    all.operations.sort_stable();
    let skipped = |row: &&String| row.ends_with("\tskipped");
    let skipped = all.digests.iter().filter(skipped).count();
    let built = all.digests.len() - skipped;
    let mut reasons = vec!["part\tside\treason\taction\tcount".to_owned()];
    for (what, n) in [("built", built), ("skipped", skipped)] {
        if n > 0 {
            reasons.push(format!("bench\t-\t{what}\t-\t{n}"));
        }
    }
    let rows = all.tally.iter();
    reasons.extend(
        rows.map(|((side, reason, action), n)| format!("bench\t{side}\t{reason}\t{action}\t{n}")),
    );
    println!("{}", reasons.join("\n"));
    if let Ok(folder) = std::env::var("HD_CORPUS_OUT") {
        let folder = root.join(folder);
        std::fs::create_dir_all(&folder)?;
        let head =
            "program\tside\titem\tfunction\targuments\toffset\torigin\taction\tsubject\treason";
        all.operations.insert(0, head.to_owned());
        for (name, rows) in [
            ("reasons.tsv", &reasons),
            ("digests.tsv", &all.digests),
            ("operations.tsv", &all.operations),
        ] {
            std::fs::write(folder.join(name), rows.join("\n") + "\n")?;
        }
    }
    Ok(())
}
