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

use hd_base::WasmTarget;
use hd_base::wire::{Reader, Writer};

use crate::asked::{self, AskedRun, flag, number, put_text, put_texts, target, whole};
use crate::lock;

/// The package that was built last, whose cases run.
static PACKAGE: Mutex<Option<Arc<Package>>> = Mutex::new(None);

/// A package with its test programs kept for execution.
pub(crate) struct Package {
    root: PathBuf,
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
    /// Whether the target is wasm64.
    pub(crate) target: WasmTarget,
    pub(crate) sets_rel: Vec<u8>,
    pub(crate) cmd_job: Vec<u8>,
    pub(crate) chunk_idx: usize,
}

/// One built test module (`docs/compiler/engines-and-test-runner.md` §19.1):
/// the unit-test program (or a chunk of it), an integration test file, or a
/// doc test.
pub(crate) struct Built {
    pub(crate) wasm: Option<Vec<u8>>,
    /// The image that the program `hd` made of it.
    #[cfg(feature = "native")]
    pub(crate) native: Option<hd_run::artifact::Native>,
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
    let out = AskedRun::kept(spec.target, &spec.sets_rel, &package.set_ids, &spec.cmd_job)
        .and_then(|run| run.go(true, &store));
    crate::publish_last(store);
    let out = out?;
    let mut r = Reader::new(&out.reply);
    let count = if flag(&mut r) { r.count() } else { 0 };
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
    *lock(&PACKAGE) = Some(Arc::new(Package {
        root,
        set_ids,
        built: Vec::new(),
    }));
    Ok(Vec::new())
}

/// Deposits the modules of a `CMD_TEST_PROGRAM` job directly from `BlobArena`
/// into the active [`Package`]. The answer is the rest of the job's, and what
/// each module that has a host says of itself; one without modules stays as it
/// is.
pub(crate) fn push_built(
    sink_meta: &[u8],
    run: &AskedRun,
    out: hd_driver::host::RawDriverOut,
) -> Result<Vec<u8>, String> {
    let mut sm = Reader::new(sink_meta);
    let link = flag(&mut sm);
    let here = flag(&mut sm);
    let file = sm.str().to_owned();
    whole(&sm)?;

    let mut r = Reader::new(&out.reply);
    let built = flag(&mut r);
    let mut modules = Vec::new();
    for _ in 0..if built { r.count() } else { 0 } {
        let (wasm_id, _pos_id, classes) = (r.u32(), r.u32(), r.str());
        let wasm = (wasm_id != 0)
            .then(|| out.blobs.read(wasm_id))
            .transpose()?;
        modules.push((wasm, classes));
    }
    let mut ans = Writer { bytes: vec![1] };
    ans.bytes.extend_from_slice(r.rest());
    ans.len_of(&modules);
    for (wasm, _) in &modules {
        let hosted = wasm.as_deref().filter(|_| link && here);
        ans.u8(u8::from(hosted.is_some()));
        if let Some(wasm) = hosted {
            asked::build::put_said(&mut ans, wasm);
        }
    }
    if link {
        if !built {
            // `hd` counts a program that has no module too.
            modules.push((None, ""));
        }
        let mut guard = lock(&PACKAGE);
        let pkg = guard.as_mut().ok_or("internal: no test package is open")?;
        let pkg = Arc::get_mut(pkg).ok_or("internal: test package is already running")?;
        let sets_rel = asked::relativize_sets(&run.sets_raw, &pkg.set_ids)?;
        for (chunk_idx, (wasm, classes)) in modules.into_iter().enumerate() {
            pkg.built.push(Built {
                wasm,
                #[cfg(feature = "native")]
                native: None,
                here,
                file: file.clone(),
                classes: classes.into(),
                rebuild: Some(RebuildSpec {
                    target: run.target,
                    sets_rel: sets_rel.clone(),
                    cmd_job: run.job.clone(),
                    chunk_idx,
                }),
                line_table: OnceLock::new(),
            });
        }
    }
    Ok(if built { ans.bytes } else { out.reply })
}

/// `test package`: the package whose cases run, which the program `hd` built
/// itself. It keeps what names the frames of a panic.
pub(crate) fn handed(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let root = PathBuf::from(r.str());
    let built = (0..r.count())
        .map(|_| {
            let form = r.u8();
            Ok(Built {
                wasm: (form == 1).then(|| r.blob().to_vec()),
                #[cfg(feature = "native")]
                native: (form == 2).then(|| asked::build::image(r)).transpose()?,
                here: flag(r),
                file: r.str().to_owned(),
                classes: r.str().into(),
                rebuild: None,
                line_table: OnceLock::new(),
            })
        })
        .collect::<Result<_, String>>()?;
    whole(r)?;
    *lock(&PACKAGE) = Some(Arc::new(Package {
        root,
        set_ids: Vec::new(),
        built,
    }));
    Ok(Vec::new())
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
        *lock(&PACKAGE) = Some(Arc::new(Package {
            root,
            set_ids,
            built,
        }));
    }
    Ok(vec![u8::from(there)])
}

/// `test keep`: caches the built test modules of the active [`Package`] at
/// `place` unless a source file changed on disk, once this run's cases run.
pub(crate) fn keep(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let place = asked::place(r);
    whole(r)?;
    let pkg = package()?;
    let changed = pkg.set_ids.iter().any(|&id| asked::set_changed(id));
    if !changed {
        crate::keep_later(move |store| place.write(store, &built_bytes(&pkg.built)));
    }
    Ok(Vec::new())
}

fn built_bytes(built: &[Built]) -> Vec<u8> {
    let size = |b: &Built| b.wasm.as_ref().map_or(0, Vec::len) + b.file.len() + b.classes.len();
    let mut w = Writer::default();
    // 32 is more than the lengths and flags of one take.
    (w.bytes).reserve(4 + built.iter().map(|b| size(b) + 32).sum::<usize>());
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
            w.u8(r.target.byte());
            w.blob(&r.sets_rel);
            w.blob(&r.cmd_job);
            w.u32(u32::try_from(r.chunk_idx).unwrap_or(u32::MAX));
        }
    }
    w.bytes
}

fn read_built(bytes: &[u8]) -> Option<Vec<Built>> {
    let mut r = Reader::new(bytes);
    let mut built = Vec::new();
    for _ in 0..r.count() {
        built.push(Built {
            wasm: flag(&mut r).then(|| r.blob().to_vec()),
            #[cfg(feature = "native")]
            native: None,
            here: flag(&mut r),
            file: r.str().to_owned(),
            classes: r.str().into(),
            rebuild: if flag(&mut r) {
                Some(RebuildSpec {
                    target: target(&mut r).ok()?,
                    sets_rel: r.blob().to_vec(),
                    cmd_job: r.blob().to_vec(),
                    chunk_idx: r.u32() as usize,
                })
            } else {
                None
            },
            line_table: OnceLock::new(),
        });
    }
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
