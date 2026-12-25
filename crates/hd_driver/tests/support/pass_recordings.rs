//! Records the passes of a build of the corpus (`hd_tir::replay`) for the
//! self-hosted passes to replay (`selfhost/src/bin/passes.hd`, #3384):
//!
//! ```sh
//! HD_PASS_RECORDINGS=DIR cargo test -p hd_driver --test selfhost
//! ```
//!
//! Each program is built through the dev and the release pipeline, and the
//! recordings are added to those in `DIR`, of which each pass keeps a
//! uniform sample: the lowest hashes of a body with its answers. The settings:
//!
//! - `HD_STAGE_ONLY` narrows the corpus, as for the stages;
//! - `HD_PASS_KEEP` is the megabytes a pass keeps of the bodies it changes,
//!   and half of that of the others;
//! - `HD_PASS_WASM64=1` builds every tenth program for Wasm64;
//! - `HD_PASS_SECONDS` stops a run, which prints the `HD_PASS_FROM` that
//!   the next one starts at.
//!
//! The recordings of pass `P` are `DIR/P/changed-K.rec` and
//! `DIR/P/same-K.rec`, each a run of length-prefixed recordings of up to
//! [`FILE`] bytes.
use std::collections::BTreeMap;
use std::path::Path;

use hd_driver::{BuildProfile, Goal, OptLevel, Packages, WasmTarget};

/// A file's size limit, so a replay holds one file at a time.
const FILE: usize = 4 << 20;

/// The programs, the benchmarks first, then the examples and the
/// conformance cases: each file is one package's module.
fn programs(root: &Path, files: &[String]) -> Vec<(String, String)> {
    let conformance = super::linked_conformance(root);
    let bench: Vec<String> = std::fs::read_dir(root.join("bench/programs"))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .map(|name| format!("bench/programs/{name}/main.hd"))
        .collect();
    let bench = std::collections::BTreeSet::from_iter(bench);
    let first = |f: &&String| f.starts_with("examples/") || f.starts_with("spec/");
    let (chosen, rest): (Vec<&String>, Vec<&String>) = files.iter().partition(first);
    (bench.iter().chain(chosen).chain(rest))
        .filter(|f| !f.starts_with("lib/std/"))
        .filter(|f| {
            f.strip_prefix("spec/conformance/")
                .is_none_or(|case| conformance.contains(case))
        })
        .filter_map(|f| Some((f.clone(), std::fs::read_to_string(root.join(f)).ok()?)))
        .collect()
}

/// The pipelines each program is built through.
const LEVELS: [OptLevel; 2] = [OptLevel::Dev, OptLevel::Optimized];

/// The programs that share a store, whose memory their builds fill.
const BATCH: usize = 200;

/// Adds the corpus's recordings to those in `dir`, on the stack `hd`
/// compiles on. Cost: two builds per program, which share a store per
/// [`BATCH`], so std is checked once in each.
pub fn record(root: &Path, dir: &Path, files: &[String]) {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(hd_sched::pool::WORKER_STACK)
            .spawn_scoped(s, || record_corpus(root, dir, files))
            .expect("a thread")
            .join()
            .expect("the recording");
    });
}

fn setting(name: &str, otherwise: usize) -> usize {
    std::env::var(name).map_or(otherwise, |n| n.parse().expect("a number"))
}

fn record_corpus(root: &Path, dir: &Path, files: &[String]) {
    let keep = setting("HD_PASS_KEEP", 16) << 20;
    let limits = [keep, keep / 2];
    let from = setting("HD_PASS_FROM", 0);
    let seconds = setting("HD_PASS_SECONDS", usize::MAX);
    let (wasm_target, stride) = if std::env::var_os("HD_PASS_WASM64").is_some() {
        (WasmTarget::Wasm64, 10)
    } else {
        (WasmTarget::Wasm32, 1)
    };
    let started = std::time::Instant::now();
    let programs = programs(root, files);
    let mut store = hd_cache::MemoryStore::default();
    // The first program's modules with recording off: it changes no build.
    let mut plain = LEVELS.map(|level| {
        let (_, text) = programs.get(from)?;
        build(&store, text, wasm_target, level)
    });
    hd_tir::replay::record_passes(Some(limits));
    let (mut built, mut failed, mut at) = (0, 0, from);
    while let Some((_, text)) = programs.get(at)
        && started.elapsed().as_secs() < seconds as u64
    {
        if built % BATCH == 0 {
            store = hd_cache::MemoryStore::default();
        }
        for (k, level) in LEVELS.into_iter().enumerate() {
            let wasm = build(&store, text, wasm_target, level);
            failed += usize::from(wasm.is_none());
            if at == from {
                assert!(wasm == plain[k].take(), "recording changed a module");
            }
        }
        built += 1;
        at += stride;
    }
    let recorded = hd_tir::replay::take_recorded();
    hd_tir::replay::record_passes(None);
    println!("{built} programs, {failed} builds gave no module");
    if at < programs.len() {
        println!("next: HD_PASS_FROM={at} of {}", programs.len());
    }
    for (pass, kept) in recorded {
        let folder = dir.join(pass);
        std::fs::create_dir_all(&folder).expect("the pass's directory");
        let new = [kept.changed.len(), kept.same.len()];
        let changed = write_side(&folder, "changed", kept.changed, limits[0]);
        let same = write_side(&folder, "same", kept.same, limits[1]);
        println!(
            "{pass}: changed {changed} ({} of {} met), same {same} ({} of {}), {} with another's input",
            new[0], kept.met[0], new[1], kept.met[1], kept.variants
        );
        for (why, n) in &kept.skipped {
            println!("    {n} not written: {why}");
        }
    }
}

/// Builds one program: its module, if it gave one. A file with no `main` is
/// linked as a fixture, every function of it a root.
fn build(
    store: &hd_cache::MemoryStore,
    text: &str,
    wasm_target: WasmTarget,
    level: OptLevel,
) -> Option<Vec<u8>> {
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", text);
    let host = hd_testkit::serial_host(&sources, store);
    let packages = Packages {
        wasm_target,
        target: hd_driver::EngineTarget::Wasmtime,
        level,
        build_profile: match level {
            OptLevel::Dev => BuildProfile::default(),
            OptLevel::Optimized => BuildProfile::Release,
        },
        ..Packages::default()
    };
    let main = (text.lines()).any(|l| {
        let l = l.strip_prefix("pub ").unwrap_or(l);
        l.starts_with("fn main(") || l.starts_with("fn main!(")
    });
    let goal = if main {
        Goal::Program {
            entry: "main".to_owned(),
        }
    } else {
        Goal::Fixture {
            modules: vec!["main".to_owned()],
        }
    };
    hd_driver::build_packages(&host, "app", &packages, &goal).wasm
}

/// The key a recording is sampled by: [`hd_tir::replay::key`] and its
/// address width, or `None` when malformed.
fn key(recording: &[u8]) -> Option<(u128, u8)> {
    let mut r = hd_base::wire::Reader::new(recording);
    let _ = (r.str(), r.str());
    let width = r.u8();
    let input = r.blob();
    let questions = r.blob();
    r.ok()
        .then(|| (hd_tir::replay::key(input, questions), width))
}

/// Adds one side's recordings to those `folder` holds, and keeps those of
/// the lowest hashes up to `limit` bytes, in hash order, split into files:
/// how many it holds then. Files past the last are emptied, which a replay
/// reads as none.
fn write_side(folder: &Path, side: &str, new: BTreeMap<u128, Vec<u8>>, limit: usize) -> usize {
    let mut all: BTreeMap<(u128, u8), Vec<u8>> = BTreeMap::new();
    for bytes in new.into_values() {
        all.extend(key(&bytes).map(|k| (k, bytes)));
    }
    for k in 0.. {
        let Ok(file) = std::fs::read(folder.join(format!("{side}-{k:03}.rec"))) else {
            break;
        };
        let mut r = hd_base::wire::Reader::new(&file);
        while !r.at_end() {
            let bytes = r.blob().to_vec();
            all.extend(key(&bytes).map(|k| (k, bytes)));
        }
    }
    let mut files: Vec<Vec<u8>> = vec![Vec::new()];
    let (mut kept, mut total) = (0, 0);
    for bytes in all.values() {
        total += bytes.len();
        if total > limit {
            break;
        }
        kept += 1;
        if files
            .last()
            .is_some_and(|f| !f.is_empty() && f.len() + bytes.len() > FILE)
        {
            files.push(Vec::new());
        }
        let file = files.last_mut().expect("a file");
        let len = u32::try_from(bytes.len()).expect("a recording under 4 GiB");
        file.extend_from_slice(&len.to_le_bytes());
        file.extend_from_slice(bytes);
    }
    for k in 0.. {
        let path = folder.join(format!("{side}-{k:03}.rec"));
        match files.get(k) {
            Some(bytes) => std::fs::write(&path, bytes).expect("write a recording"),
            None if path.exists() => std::fs::write(&path, []).expect("empty a recording"),
            None => break,
        }
    }
    kept
}
