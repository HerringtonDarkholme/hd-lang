//! Kept test-program modules and lazy panic line-table handles for `hd test`
//! (`docs/compiler/engines-and-test-runner.md` §19).
//!
//! Test program discovery, compilation requests, case planning, and reporting
//! live in `selfhost/src/command/{test_plan,test_jobs,test,test_run}.hd` and
//! `driver_stage.hd` (`CMD_TEST_PROGRAM`). Here sit only the kept `.wasm`
//! handles (deposited directly from `BlobArena` with zero copy across
//! `hd.wasm`), cache read/write of built modules, and lazy `hd.positions`
//! line-table lookup on the first trap of a test program.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};

use crate::asked::{self, flag, number, put_text, put_texts, whole};
use crate::lock;

/// The package that was built last, whose cases run.
static PACKAGE: Mutex<Option<Arc<Package>>> = Mutex::new(None);

/// A package with its test programs kept for execution.
pub(crate) struct Package {
    root: PathBuf,
    std: &'static hd_driver::StandardLibrary,
    /// Current-process source set IDs (`[root, deps...]`), used to check
    /// disk-change safety on `test keep` and to rebuild lazy `test frames`.
    set_ids: Vec<usize>,
    pub(crate) built: Vec<Built>,
}

/// Set-independent rebuild metadata saved per test program so `test frames`
/// computes `hd.positions` lazily on first trap (both in the build process and
/// after a `test kept` cache hit).
#[derive(Clone)]
pub(crate) struct RebuildSpec {
    pub(crate) toolchain: Hash128,
    pub(crate) sets_rel: Vec<u8>,
    pub(crate) cmd_job: Vec<u8>,
    pub(crate) chunk_idx: usize,
}

/// One built test module (`docs/compiler/engines-and-test-runner.md` §19.1):
/// the unit-test program (or a chunk of it), an integration test file, or a
/// doc test.
pub(crate) struct Built {
    pub(crate) wasm: Option<Vec<u8>>,
    /// Whether it holds integration tests or a doc test, which run with the
    /// package directory as their working directory and a closed standard
    /// input (`cli.test.env.cwd`, `cli.test.env.stdin`).
    pub(crate) here: bool,
    /// The integration test file or doc test path; empty for unit tests.
    pub(crate) file: String,
    /// Its frame classes (`Positions::classes`), which a property failure's
    /// origin reads (`std-testing.prop.origin`).
    pub(crate) classes: Arc<str>,
    rebuild: Option<RebuildSpec>,
    line_table: OnceLock<Result<Vec<u8>, String>>,
}

impl Package {
    pub(crate) fn root(&self) -> &std::path::Path {
        &self.root
    }

    pub(crate) fn std(&self) -> &'static hd_driver::StandardLibrary {
        self.std
    }

    /// Lazily resolves the panic line table of program `p` on its first trap.
    fn line_table(&self, p: usize) -> Result<Vec<u8>, String> {
        let Some(built) = self.built.get(p) else {
            return Ok(0u32.to_le_bytes().to_vec());
        };
        let Some(wasm) = built.wasm.as_deref() else {
            return Ok(0u32.to_le_bytes().to_vec());
        };
        built
            .line_table
            .get_or_init(|| {
                let Some(spec) = &built.rebuild else {
                    return Ok(0u32.to_le_bytes().to_vec());
                };
                rebuild_line_table(self, spec, wasm)
            })
            .clone()
    }
}

/// Re-runs `spec` with `force_positions = true` (hitting `EntryKind::Link`),
/// checks that the rebuilt Wasm matches `kept_wasm`, and returns the line
/// table sections.
fn rebuild_line_table(
    package: &Package,
    spec: &RebuildSpec,
    kept_wasm: &[u8],
) -> Result<Vec<u8>, String> {
    let store = crate::last_store();
    let out = asked::run_test_frames(
        &package.set_ids,
        &spec.sets_rel,
        spec.toolchain,
        &spec.cmd_job,
        &store,
    );
    crate::publish_last(store);
    let out = out?;
    let mut r = Reader::new(&out.reply);
    let count = r.count();
    let mut found = None;
    for i in 0..count {
        let (wasm_id, pos_id, _cls) = (r.u32(), r.u32(), r.str());
        if i == spec.chunk_idx {
            found = Some((wasm_id, pos_id));
        }
    }
    let Some((wasm_id, pos_id)) = found.filter(|(w, _)| *w != 0) else {
        return Ok(0u32.to_le_bytes().to_vec());
    };
    let rebuilt_wasm = out.blobs.read(wasm_id)?;
    if rebuilt_wasm != kept_wasm {
        return Ok(0u32.to_le_bytes().to_vec());
    }
    let pos_bytes = out.blobs.read(pos_id)?;
    crate::selfhost::line_table(kept_wasm, &pos_bytes)
}

/// `test begin`: starts a fresh test-module table for the package rooted at
/// `root` with current-process source set handles `set_ids`.
pub(crate) fn begin(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let root = PathBuf::from(r.str());
    let set_ids: Vec<usize> = (0..r.count()).map(|_| number(r)).collect();
    whole(r)?;
    let std = crate::stdlib::library()?;
    *lock(&PACKAGE) = Some(Arc::new(Package {
        root,
        std,
        set_ids,
        built: Vec::new(),
    }));
    Ok(Vec::new())
}

/// Deposits test modules from a `CMD_TEST_PROGRAM` `"driver"` run directly
/// from `BlobArena` into the active [`Package`], returning `compiled_meta` plus
/// host `said` sections for `here` modules.
pub(crate) fn push_built(
    sink_meta: &[u8],
    toolchain: Hash128,
    sets_raw: &[u8],
    cmd_job: &[u8],
    out: &hd_driver::host::RawDriverOut,
) -> Result<Vec<u8>, String> {
    let mut sm = Reader::new(sink_meta);
    let link = flag(&mut sm);
    let here = flag(&mut sm);
    let file = sm.str().to_owned();
    whole(&sm)?;

    let mut r = Reader::new(&out.reply);
    let count = r.count();
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        let (wasm_id, _pos_id, classes) = (r.u32(), r.u32(), r.str().to_owned());
        let wasm = (wasm_id != 0)
            .then(|| out.blobs.read(wasm_id))
            .transpose()?;
        items.push((wasm, classes));
    }
    let compiled_meta = r.blob();
    whole(&r)?;

    let mut ans = Writer::default();
    ans.bytes.extend_from_slice(compiled_meta);
    ans.len_of(&items);

    if !link {
        for _ in 0..items.len() {
            ans.u8(0);
        }
        return Ok(ans.bytes);
    }

    let mut guard = lock(&PACKAGE);
    let pkg = guard
        .as_mut()
        .ok_or_else(|| "internal: no test package is open".to_owned())?;
    let pkg =
        Arc::get_mut(pkg).ok_or_else(|| "internal: test package is already running".to_owned())?;
    let sets_rel = asked::relativize_sets(sets_raw, &pkg.set_ids)?;
    for (chunk_idx, (wasm, classes)) in items.into_iter().enumerate() {
        let hosted = wasm.as_deref().filter(|_| here);
        ans.u8(u8::from(hosted.is_some()));
        if let Some(wasm) = hosted {
            asked::build::put_said(&mut ans, wasm);
        }
        pkg.built.push(Built {
            wasm,
            here,
            file: file.clone(),
            classes: classes.into(),
            rebuild: Some(RebuildSpec {
                toolchain,
                sets_rel: sets_rel.clone(),
                cmd_job: cmd_job.to_vec(),
                chunk_idx,
            }),
            line_table: OnceLock::new(),
        });
    }
    Ok(ans.bytes)
}

/// `test kept`: loads previously cached test modules from `place` into the
/// active [`Package`], returning `[1]` on hit or `[0]` on miss.
pub(crate) fn kept(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let root = PathBuf::from(r.str());
    let set_ids: Vec<usize> = (0..r.count()).map(|_| number(r)).collect();
    let place = asked::place(r);
    whole(r)?;
    let store = crate::last_store();
    let built = place.read(&store).and_then(|bytes| read_built(&bytes));
    crate::publish_last(store);
    let there = built.is_some();
    if let Some(built) = built {
        let std = crate::stdlib::library()?;
        *lock(&PACKAGE) = Some(Arc::new(Package {
            root,
            std,
            set_ids,
            built,
        }));
    }
    Ok(vec![u8::from(there)])
}

/// `test keep`: caches the built test modules of the active [`Package`] at
/// `place` unless a source file changed on disk.
pub(crate) fn keep(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let place = asked::place(r);
    whole(r)?;
    let pkg = package()?;
    let changed = pkg.set_ids.iter().any(|&id| asked::set_changed(id));
    if !changed {
        let store = crate::last_store();
        let bytes = built_bytes(&pkg.built);
        place.write(&store, &bytes);
        crate::publish_last(store);
    }
    Ok(Vec::new())
}

fn built_bytes(built: &[Built]) -> Vec<u8> {
    let mut w = Writer::default();
    w.len_of(built);
    for b in built {
        w.u8(u8::from(b.wasm.is_some()));
        if let Some(wasm) = &b.wasm {
            w.blob(wasm);
        }
        w.u8(u8::from(b.here));
        w.str(&b.file);
        w.str(&b.classes);
        w.u8(u8::from(b.rebuild.is_some()));
        if let Some(r) = &b.rebuild {
            w.hash(r.toolchain);
            w.blob(&r.sets_rel);
            w.blob(&r.cmd_job);
            w.u32(u32::try_from(r.chunk_idx).unwrap_or(u32::MAX));
        }
    }
    w.bytes
}

fn read_built(bytes: &[u8]) -> Option<Vec<Built>> {
    let mut r = Reader::new(bytes);
    let built = (0..r.count())
        .map(|_| Built {
            wasm: flag(&mut r).then(|| r.blob().to_vec()),
            here: flag(&mut r),
            file: r.str().to_owned(),
            classes: r.str().into(),
            rebuild: flag(&mut r).then(|| RebuildSpec {
                toolchain: r.hash(),
                sets_rel: r.blob().to_vec(),
                cmd_job: r.blob().to_vec(),
                chunk_idx: r.u32() as usize,
            }),
            line_table: OnceLock::new(),
        })
        .collect();
    (r.ok() && r.at_end()).then_some(built)
}

/// The package whose cases run.
pub(crate) fn package() -> Result<Arc<Package>, String> {
    lock(&PACKAGE)
        .clone()
        .ok_or_else(|| "internal: no package is built".to_owned())
}

/// `test classes`: the frame classes of each program of the active package.
pub(crate) fn classes(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let pkg = package()?;
    whole(r)?;
    let mut out = Writer::default();
    let classes: Vec<_> = pkg.built.iter().map(|b| &*b.classes).collect();
    put_texts(&mut out, &classes);
    Ok(out.bytes)
}

/// `test frames`: the line table of a program of the active package, computed
/// lazily on first trap.
pub(crate) fn frames(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let pkg = package()?;
    let program = r.u32() as usize;
    whole(&r)?;
    let mut out = Writer::default();
    let table = pkg.line_table(program);
    put_text(&mut out, table.as_ref().err().map(String::as_str));
    out.bytes.extend(table.unwrap_or_default());
    Ok(out.bytes)
}
