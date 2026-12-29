//! Compiler half of `hd test` (`selfhost/src/command/test_jobs.hd`): builds
//! test programs, caches their modules, and provides panic line tables / source text.

#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use hd_base::wire::{Reader, Writer};
use hd_driver::Goal;
use hd_project::SourceSet as _;

use crate::asked::{self, flag, put_text, put_texts, text_owned};
use crate::engine::EngineKind;
use crate::{disk, lock, with_host};

struct Asked {
    number: usize,
    root: PathBuf,
    file: Option<String>,
    filter: Option<String>,
    engine: EngineKind,
    release: bool,
    chunks: bool,
    without: hd_base::HashSet<String>,
    docs: Vec<(String, String)>,
}

impl Asked {
    fn read(r: &mut Reader<'_>) -> Result<Asked, String> {
        let number = asked::number(r);
        let root = PathBuf::from(r.str());
        let (file, filter) = (text_owned(r), text_owned(r));
        let engine = asked::build::engine(r)?;
        let (release, chunks) = (flag(r), flag(r));
        let mut wr = Reader::new(r.blob());
        let without = (0..wr.count()).map(|_| wr.str().to_owned()).collect();
        let docs = (0..wr.count())
            .map(|_| (wr.str().to_owned(), wr.str().to_owned()))
            .collect();
        Ok(Asked {
            number,
            root,
            file,
            filter,
            engine,
            release,
            chunks,
            without,
            docs,
        })
    }
}

static PACKAGE: Mutex<Option<Arc<Package>>> = Mutex::new(None);

fn small(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

pub(crate) struct Package {
    asked: Asked,
    loaded: disk::Program,
    pub(crate) built: Vec<Built>,
    again: OnceLock<Vec<Option<Arc<hd_driver::Positions>>>>,
}

impl Package {
    pub(crate) fn root(&self) -> &std::path::Path {
        &self.asked.root
    }

    pub(crate) fn std(&self) -> &'static hd_driver::StandardLibrary {
        self.loaded.std
    }

    #[cfg(feature = "wasmtime")]
    pub(crate) fn release(&self) -> bool {
        self.asked.release
    }

    pub(crate) fn engine(&self) -> EngineKind {
        self.asked.engine
    }

    fn frames(&self, p: usize) -> Option<&Arc<hd_driver::Positions>> {
        let kept = self.built.get(p)?.frames.as_ref();
        kept.or_else(|| {
            self.again
                .get_or_init(|| {
                    let mut program = self.loaded.clone();
                    let store = crate::last_store();
                    make(&mut program, &self.asked, &store)
                        .1
                        .into_iter()
                        .zip(&self.built)
                        .map(|(b, s)| (b.wasm == s.wasm).then_some(b.frames).flatten())
                        .collect()
                })
                .get(p)?
                .as_ref()
        })
    }
}

fn hold(asked: Asked, loaded: disk::Program, built: Vec<Built>) {
    *lock(&PACKAGE) = Some(Arc::new(Package {
        asked,
        loaded,
        built,
        again: OnceLock::new(),
    }));
}

fn begin(asked: &Asked) -> Result<disk::Program, String> {
    let last = lock(&PACKAGE).take();
    if let Some(last) = last {
        asked::forget(last.asked.number);
    }
    asked::loaded(asked.number)
}

pub(crate) fn kept(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let asked = Asked::read(r)?;
    let place = asked::place(r);
    asked::whole(r)?;
    let store = crate::last_store();
    let built = place.read(&store).and_then(|bytes| read_built(&bytes));
    crate::publish_last(store);
    let there = built.is_some();
    if let Some(built) = built {
        let loaded = begin(&asked)?;
        hold(asked, loaded, built);
    }
    Ok(vec![there.into()])
}

pub(crate) fn programs(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let asked = Asked::read(&mut r)?;
    asked::whole(&r)?;
    let loaded = begin(&asked)?;
    let store = crate::last_store();
    let mut program = loaded.clone();
    let (answer, built) = make(&mut program, &asked, &store);
    crate::publish_last(store);
    hold(asked, loaded, built);
    Ok(answer)
}

pub(crate) fn keep(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let place = asked::place(r);
    asked::whole(r)?;
    let package = package()?;
    let store = crate::last_store();
    let bytes = built_bytes(&package.built);
    asked::cache_put(Some(place), &package.loaded, &store, &bytes);
    crate::publish_last(store);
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
            frames: None,
            classes: r.str().into(),
        })
        .collect();
    (r.ok() && r.at_end()).then_some(built)
}

pub(crate) struct Built {
    pub(crate) wasm: Option<Vec<u8>>,
    pub(crate) here: bool,
    pub(crate) file: String,
    frames: Option<Arc<hd_driver::Positions>>,
    pub(crate) classes: Arc<str>,
}

fn make(
    program: &mut disk::Program,
    asked: &Asked,
    store: &dyn hd_cache::CacheStore,
) -> (Vec<u8>, Vec<Built>) {
    let every = program.sources.clone();
    program.sources.retain(|p| !asked.without.contains(p));
    for (path, text) in &asked.docs {
        program.sources.add_synthetic(path, text);
    }
    let docs: Vec<String> = asked.docs.iter().map(|(p, _)| p.clone()).collect();
    let tested = hd_driver::Tested {
        only: asked.file.as_deref(),
        docs: &docs,
        joined: asked.file.is_none(),
    };
    let specs = hd_driver::test_programs(&program.package, &program.sources, &tested, store);
    let executor = crate::executor_of(crate::default_jobs());
    let pipeline = crate::Pipeline::of(asked.engine, asked.release);
    let mut packages = hd_driver::Packages {
        target: pipeline.target,
        level: pipeline.level,
        features: pipeline.features,
        test_chunks: asked.chunks.then_some(hd_driver::ChunkPrice::MEASURED),
        ..program.packages()
    };
    packages.host_declaration_sources[0] = &every;
    let mut file_places: hd_base::HashMap<String, u32> = hd_base::HashMap::default();
    let mut file_rows = Writer::default();
    let mut answer = Writer::default();
    answer.len_of(&specs);
    let mut built = Vec::new();
    let mut positions = hd_driver::PositionPool::default();
    for spec in specs {
        let sources = program.sources.for_test(&spec.keep);
        let goal = Goal::Tests {
            module: spec.module,
            filter: asked.filter.clone(),
        };
        let mut out = with_host(program.std, sources.as_ref(), store, executor, |host| {
            hd_driver::build_packages(host, &program.package, &packages, &goal)
        });
        crate::note_built(&out);
        let file = spec.file.as_deref();
        put_text(&mut answer, file);
        let mut reports = out.reports.clone();
        reports.append(&mut out.ungranted);
        answer
            .bytes
            .extend(hd_driver::diagnostics::encode(&reports));
        answer.hash(out.toolchain);
        answer.hash(out.pipeline);
        answer.len_of(&out.files);
        for (i, path) in out.files.iter().enumerate() {
            let at = if let Some(&at) = file_places.get(path) {
                at
            } else {
                let at = small(file_places.len());
                file_places.insert(path.clone(), at);
                file_rows.str(path);
                let hash = out
                    .source_hashes
                    .get(i)
                    .copied()
                    .flatten()
                    .unwrap_or_else(|| {
                        hd_base::hash128(out.texts.get(i).map_or("", |t| t).as_bytes())
                    });
                file_rows.hash(hash);
                at
            };
            answer.u32(at);
        }
        let own = if file.is_none() { out.files.len() } else { 0 };
        answer.u32(small(own));
        for i in 0..own {
            let reached = out.uses.get(i).map_or(&[][..], Vec::as_slice);
            answer.len_of(reached);
            for &f in reached {
                answer.u32(small(f));
            }
        }
        answer.len_of(&out.tests);
        for c in &out.tests {
            answer.u32(c.chunk);
            for s in [&c.file, &c.name, &c.kind] {
                answer.str(s);
            }
            answer.u32(c.line);
            put_text(&mut answer, c.ignore.as_deref());
            put_text(&mut answer, c.expect_panic.as_deref());
            answer.u8(u8::from(c.run.is_some()));
            if let Some((test, init)) = c.run {
                answer.u32(test);
                answer.u32(init);
            }
            answer.u8(0);
            answer.str("");
            answer.u32(0);
            put_text(&mut answer, None);
        }
        let needs = if file.is_none() {
            &out.case_needs[..]
        } else {
            &[]
        };
        answer.len_of(needs);
        for (f, names) in needs {
            answer.str(f);
            put_texts(&mut answer, names);
        }
        let property = out.tests.iter().any(|c| c.kind.starts_with("it_prop"));
        let positions = Arc::new(out.positions(&mut positions));
        let modules: Vec<Option<Vec<u8>>> = if out.chunks.is_empty() {
            vec![out.wasm]
        } else {
            out.chunks.into_iter().map(Some).collect()
        };
        answer.len_of(&modules);
        for wasm in modules {
            let hosted = wasm.as_deref().filter(|_| spec.here);
            answer.u8(hosted.is_some().into());
            if let Some(wasm) = hosted {
                asked::build::put_said(&mut answer, wasm);
            }
            let classes = match &wasm {
                Some(wasm) if property => positions.classes(wasm),
                _ => Ok(String::new()),
            }
            .unwrap_or_else(|why| panic!("internal: {why}"));
            built.push(Built {
                wasm,
                here: spec.here,
                file: spec.file.clone().unwrap_or_default(),
                frames: Some(Arc::clone(&positions)),
                classes: classes.into(),
            });
        }
    }
    let mut all = Writer::default();
    all.u32(small(file_places.len()));
    all.bytes.extend(file_rows.bytes);
    all.bytes.extend(answer.bytes);
    (all.bytes, built)
}

pub(crate) fn package() -> Result<Arc<Package>, String> {
    let pkg = lock(&PACKAGE).clone();
    pkg.ok_or_else(|| "internal: no package is built".to_owned())
}

pub(crate) fn classes(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let package = package()?;
    asked::whole(r)?;
    let mut out = Writer::default();
    let classes: Vec<_> = package.built.iter().map(|b| &*b.classes).collect();
    put_texts(&mut out, &classes);
    Ok(out.bytes)
}

pub(crate) fn frames(mut r: Reader<'_>) -> Result<Vec<u8>, String> {
    let package = package()?;
    let program = r.u32() as usize;
    asked::whole(&r)?;
    let wasm = package.built.get(program).and_then(|b| b.wasm.as_deref());
    let table = if let (Some(wasm), Some(positions)) = (wasm, package.frames(program)) {
        let sources = &package.loaded.sources;
        positions
            .section(wasm, &|file| sources.display(file))
            .and_then(|placed| crate::selfhost::line_table(wasm, &placed))
    } else {
        Ok(0u32.to_le_bytes().to_vec())
    };
    let mut out = Writer::default();
    put_text(&mut out, table.as_ref().err().map(String::as_str));
    out.bytes.extend(table.unwrap_or_default());
    Ok(out.bytes)
}

pub(crate) fn source(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let file = r.str().to_owned();
    asked::whole(r)?;
    let package = package()?;
    let sources = &package.loaded.sources;
    let mut out = Writer::default();
    let text = sources.read(&file);
    put_text(
        &mut out,
        text.as_deref().map(String::from_utf8_lossy).as_deref(),
    );
    out.str(&sources.disk_path(&file).to_string_lossy());
    Ok(out.bytes)
}

#[cfg(test)]
pub(crate) fn build_tests(root: &Path, file: &str, engine: EngineKind, release: bool) {
    let mut program = disk::load_package(root).expect("package");
    let asked = Asked {
        release,
        ..asked_of(root, Some(file), engine)
    };
    make(&mut program, &asked, &crate::disk_store());
}

#[cfg(test)]
fn asked_of(root: &Path, file: Option<&str>, engine: EngineKind) -> Asked {
    Asked {
        number: 0,
        root: root.to_path_buf(),
        file: file.map(str::to_owned),
        filter: None,
        engine,
        release: false,
        chunks: engine == EngineKind::Node,
        without: hd_base::HashSet::default(),
        docs: Vec::new(),
    }
}

#[cfg(all(test, unix))]
mod stored_build_tests {
    use super::*;
    use hd_testkit::{CountingStore, Scratch};

    fn package(name: &str, n: usize) -> Scratch {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            name,
        );
        std::fs::create_dir_all(dir.join("src")).expect("src");
        std::fs::write(dir.join("hd.toml"), "[package]\nname = \"shop\"\n").expect("toml");
        for i in 0..n {
            let path = dir.join(format!("src/f{i}/m.hd"));
            std::fs::create_dir_all(path.parent().expect("dir")).expect("dir");
            std::fs::write(
                path,
                format!("pub fn v() -> i32: {i}\n\ntests:\n    it(\"v is {i}\"):\n        assert(v() == {i}, \"v\")\n"),
            )
            .expect("module");
        }
        dir
    }

    #[test]
    fn a_warm_test_build_has_constant_lookups_at_any_size() {
        for n in [1, 40] {
            let dir = package(&format!("test-stored-build-{n}"), n);
            let load = || disk::load_package(&dir).expect("package");
            assert!(stored_and_read_back(&load, &asked_of(&dir, None, EngineKind::Node)) > n);
        }
    }

    #[test]
    fn a_warm_single_file_test_build_is_one_lookup() {
        let dir = Scratch::new(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp"),
            "test-stored-single-file",
        );
        std::fs::write(
            dir.join("alone.hd"),
            include_str!("tests/programs/test_cmd/a_warm_single_file_test_build_is_one_lookup.hd"),
        )
        .expect("file");
        let load = || disk::load_file(&dir.join("alone.hd")).expect("file");
        assert!(
            stored_and_read_back(&load, &asked_of(&dir, Some("alone.hd"), EngineKind::Node)) > 3
        );
    }

    fn stored_and_read_back(load: &dyn Fn() -> disk::Program, asked: &Asked) -> usize {
        let store = CountingStore::default();
        let place = hd_driver::CachePlace::new(hd_base::Hash128(1), hd_base::Hash128(2), true);
        let mut program = load();
        let (_, built) = make(&mut program, asked, &store);
        let cold = store.gets();
        assert!(built.iter().all(|b| b.frames.is_some()));
        let bytes = built_bytes(&built);
        asked::cache_put(Some(place), &program, &store, &bytes);
        store.reset();
        let read = place
            .read(&store)
            .and_then(|kept| read_built(&kept))
            .expect("kept");
        assert_eq!(store.gets(), 1, "warm");
        assert_eq!(built_bytes(&read), bytes);
        assert!(read.iter().all(|b| b.frames.is_none()));
        cold
    }
}
