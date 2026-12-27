//! Records what links of the repository's hd files asked the emitter and what
//! the compiler answered it (`hd_driver::selfhost::recording`), for the runner
//! of the Wasm optimizer's passes to work on real functions
//! (`selfhost/tests/wasm_opt/run.ts`, #3384):
//!
//! ```sh
//! cargo run --release -p hd_driver --example link_recordings -- DIR
//! ```
//!
//! Each link holds [`BATCH`] files, every one a module whose definitions are
//! roots (`Goal::Fixture`), on Wasm32 and on Wasm64. A batch that does not
//! link is split in two, so a file that fails alone, or that the compiler
//! panics on, leaves out no other. A recording is `DIR/TARGET-N.bin`.
//!
//! cost: one build of each batch over one store and one [`Reuse`], and O(log
//! batch) more for a file left out.
//!
//! [`Reuse`]: hd_driver::Reuse
use std::collections::BTreeSet;
use std::path::Path;

use hd_base::SliceSort as _;
use hd_driver::WasmTarget;
use hd_driver::selfhost::recording;

/// The files of one link: few enough that one file's impls rarely meet
/// another's.
const BATCH: usize = 64;

/// Builds on the stack `hd` compiles on: a case nests past a main thread's.
fn main() {
    let dir = std::env::args_os()
        .nth(1)
        .expect("usage: link_recordings DIR");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::thread::Builder::new()
        .stack_size(hd_driver::sched::pool::WORKER_STACK)
        .spawn(move || record_all(&root, Path::new(&dir)))
        .expect("the builds' thread")
        .join()
        .expect("the builds");
}

/// The conformance cases a recording builds, by path under
/// `spec/conformance/`: the `runtime` phase of `cases.tsv`. A `parse` or
/// `type` case is only checked there.
fn linked_conformance(root: &Path) -> BTreeSet<String> {
    let table =
        std::fs::read_to_string(root.join("spec/conformance/cases.tsv")).expect("cases.tsv");
    (table.lines().skip(1))
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let path = cols.next()?;
            (cols.next()? == "runtime").then(|| path.to_owned())
        })
        .collect()
}

/// The hd files to link, below `root`.
fn corpus(root: &Path) -> Vec<String> {
    let mut dirs = ["spec/conformance", "examples"]
        .map(|dir| root.join(dir))
        .to_vec();
    let mut files = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("a folder of the checkout") {
            let path = entry.expect("a folder's entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "hd") {
                let own = path.strip_prefix(root).expect("a path below the root");
                files.push(own.to_string_lossy().into_owned());
            }
        }
    }
    files.sort_stable();
    files
}

fn record_all(root: &Path, dir: &Path) {
    std::fs::create_dir_all(dir).expect("the recordings' directory");
    let files = corpus(root);
    let conformance = linked_conformance(root);
    let own: Vec<(usize, String)> = (files.iter().enumerate())
        .filter(|(_, f)| {
            f.strip_prefix("spec/conformance/")
                .is_none_or(|case| conformance.contains(case))
        })
        .filter_map(|(k, f)| Some((k, std::fs::read_to_string(root.join(f)).ok()?)))
        // Only std may use a runtime module (`module.rt.std-only`).
        .filter(|(_, text)| !text.contains("use std.rt"))
        .collect();
    recording::record(true);
    for (target, name) in [
        (WasmTarget::Wasm32, "wasm32"),
        (WasmTarget::Wasm64, "wasm64"),
    ] {
        let store = hd_cache::MemoryStore::default();
        let reuse = hd_driver::Reuse::default();
        let mut pending: Vec<&[(usize, String)]> = own.chunks(BATCH).collect();
        let (mut linked, mut left_out) = (0, 0);
        while let Some(chunk) = pending.pop() {
            if let Some(bytes) = link(&store, &reuse, target, chunk) {
                std::fs::write(dir.join(format!("{name}-{linked}.bin")), bytes)
                    .expect("write a recording");
                linked += 1;
            } else if chunk.len() > 1 {
                let (a, b) = chunk.split_at(chunk.len() / 2);
                pending.extend([b, a]);
            } else {
                left_out += 1;
            }
        }
        println!("{name}: {linked} links, {left_out} files left out");
    }
    recording::record(false);
}

/// The recording of the first request of one link of `chunk`, each file the
/// module `f<k>` of a package of its own; `None` when it does not link.
fn link(
    store: &hd_cache::MemoryStore,
    reuse: &hd_driver::Reuse,
    target: WasmTarget,
    chunk: &[(usize, String)],
) -> Option<Vec<u8>> {
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", "");
    for (k, text) in chunk {
        sources.insert(&format!("f{k}.hd"), text);
    }
    let host = hd_testkit::serial_host(&sources, store);
    let packages = hd_driver::Packages {
        reuse: Some(reuse),
        wasm_target: target,
        ..hd_driver::Packages::default()
    };
    let goal = hd_driver::Goal::Fixture {
        modules: chunk.iter().map(|(k, _)| format!("f{k}")).collect(),
    };
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hd_driver::build_packages(&host, "app", &packages, &goal)
    }));
    let recorded = recording::take();
    (built.ok()?.wasm.is_some())
        .then(|| recorded.into_iter().next())
        .flatten()
}
