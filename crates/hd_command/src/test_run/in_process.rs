//! Test cases on the engine in this process, in the threads of `hd`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hd_base::wire::Reader;
use hd_host::testing::PropertyEngine;
use hd_host::{
    EngineConfig, NamedProgram, NativeBodyRunner, PreparedTest, TestEngine, TestEnvironment,
    TestHostKind, TestModule,
};
use hd_run::artifact::Native;
use hd_run::case::{CaseRun, Snapshot, TestCase};
use hd_run::{Consent, Grants, HostSetup, Limit};

use super::{CASE, Tell, program};
use crate::asked::build::Module;
use crate::asked::run::{consent, grants, libraries, limits};
use crate::asked::{flag, put_text, put_texts, text_owned as text};
use crate::engine::{ProgramLimits, in_process as engine};
use crate::node::CLibrary;
use crate::test_cmd::Package;

/// The cases of a package and what they are run with.
pub(super) struct Run {
    package: Arc<Package>,
    /// `hd test --durable` (`cli.test.durable`).
    durable: bool,
    limits: ProgramLimits,
    consent: Consent,
    /// The programs that a case may start by name (`cli.test.process`):
    /// those that run on this engine too, and the words that start the others.
    native: Vec<Child>,
    commands: Vec<(String, Vec<String>)>,
    cases: Vec<Case>,
    /// The module of the property engine, if a property runs.
    property: Option<Module>,
}

struct Child {
    name: String,
    module: Module,
    grants: Grants,
    c: Vec<CLibrary>,
}

struct Case {
    program: usize,
    test: TestCase,
    /// What its `Args.program` returns.
    name: String,
    limits: Vec<(String, Limit)>,
}

impl Run {
    pub(super) fn read(package: Arc<Package>, r: &mut Reader<'_>) -> Result<Run, String> {
        let durable = flag(r);
        let wall_ms = flag(r).then(|| r.u64());
        let consent = consent(r);
        let native = (0..r.count())
            .map(|_| {
                Ok(Child {
                    name: r.str().to_owned(),
                    module: crate::asked::module(r)?,
                    grants: grants(r),
                    c: libraries(r),
                })
            })
            .collect::<Result<_, String>>()?;
        let commands = (0..r.count())
            .map(|_| {
                let name = r.str().to_owned();
                (name, (0..r.count()).map(|_| r.str().to_owned()).collect())
            })
            .collect();
        let cases = (0..r.count()).map(|_| case(r, &package)).collect();
        // Of `std.testing.engine`, if a property runs.
        let property = flag(r).then(|| crate::asked::module(r)).transpose()?;
        Ok(Run {
            package,
            durable,
            limits: ProgramLimits { wall_ms },
            consent,
            native,
            commands,
            cases,
            property,
        })
    }

    /// Runs the cases, which are one queue in the order of the programs and
    /// their sources. Up to `jobs` workers share it by an atomic index, as in
    /// rayon's and Go's test runners: a package of many small test programs
    /// uses every worker (#2634), and a worker that drew a slow case does not
    /// keep cases that others could run (#2633). No case has a known duration
    /// to sort by.
    ///
    /// cost: every test program is compiled once before any case runs, then
    /// one instance for each case.
    pub(super) fn go(mut self, tell: &Tell) -> Result<(), String> {
        let jobs = crate::default_jobs();
        let _code = engine::code_cache();
        let config = EngineConfig {
            compilation_jobs: jobs,
            linked: true,
            ..EngineConfig::default()
        };
        let engine = TestEngine::new(config)?;
        let programs = self.prepared(&engine)?;
        // One instance of the property engine for each worker.
        let prepare = |module: &Module| {
            let compiled = match &module.native {
                Some(native) => loaded(&engine, native)?,
                None => engine.compile_image(&module.wasm)?,
            };
            engine.prepare(&compiled, TestHostKind::Unit)
        };
        let property = self.property.as_ref().map(prepare).transpose()?;
        let (children, _packs) = self.children()?;
        let taken = AtomicUsize::new(0);
        let (run, taken) = (&self, &taken);
        let (programs, property, children) = (&programs, property.as_ref(), &children);
        std::thread::scope(|scope| {
            let mut started = Vec::new();
            let mut failed = None;
            for _ in 0..jobs.min(run.cases.len()).max(1) {
                let tell = tell.clone();
                let worker = std::thread::Builder::new()
                    .stack_size(engine::worker_stack())
                    .spawn_scoped(scope, move || {
                        // One instance of the property engine for this worker's
                        // cases, made at its first property case.
                        let mut engine = None;
                        loop {
                            let place = taken.fetch_add(1, Ordering::Relaxed);
                            let Some(case) = run.cases.get(place) else {
                                return Ok(());
                            };
                            if case.test.seed.is_some() && engine.is_none() {
                                let property = property.ok_or("internal: no property engine")?;
                                let made = PropertyEngine::new(property)?;
                                engine = Some(Rc::new(RefCell::new(made)));
                            }
                            let engine = engine.clone().filter(|_| case.test.seed.is_some());
                            let program = programs[case.program]
                                .as_ref()
                                .ok_or("internal: a case of no program")?;
                            run.case(case, program, children, engine, &mut |ended| {
                                put_ended(&tell, place, &ended);
                            })?;
                        }
                    });
                match worker {
                    Ok(worker) => started.push(worker),
                    Err(e) => failed = Some(format!("cannot start a test worker: {e}")),
                }
            }
            for worker in started {
                let ended: Result<(), String> = worker
                    .join()
                    .unwrap_or_else(|_| Err("internal: a test worker failed".to_owned()));
                failed = failed.or(ended.err());
            }
            failed.map_or(Ok(()), Err)
        })
    }

    /// The test programs with cases, by their places.
    fn prepared(&self, engine: &TestEngine) -> Result<Vec<Option<PreparedTest>>, String> {
        let built = &self.package.built;
        let mut runs = vec![false; built.len()];
        for case in &self.cases {
            *runs
                .get_mut(case.program)
                .ok_or("internal: a case of no program")? = true;
        }
        // Stable across body edits. A chunk move can change which pack
        // we search, never which code is a function's.
        let mut stable = hd_base::StableHasher::new("test-package");
        stable.bytes(self.package.root().as_os_str().as_encoded_bytes());
        let stable = stable.finish();
        let prepare = |(at, runs): (usize, bool)| {
            if !runs {
                return Ok(None);
            }
            let mut id = hd_base::StableHasher::new("test-chunk");
            id.hash(stable);
            id.str(&built[at].file);
            id.u64(at as u64);
            let compiled = match &built[at].native {
                Some(native) => loaded(engine, native)?,
                None => engine.compile_test(program(&self.package, at)?, id.finish())?,
            };
            let kind = if built[at].here {
                TestHostKind::Integration
            } else {
                TestHostKind::Unit
            };
            engine.prepare(&compiled, kind).map(Some)
        };
        runs.into_iter().enumerate().map(prepare).collect()
    }

    /// The children that a case may start, each a process, and the files of those that
    /// run on this engine, for as long as the cases run.
    ///
    /// cost: one compilation of each program, from the code cache where it has the
    /// functions, and one file.
    fn children(&mut self) -> Result<(Vec<NamedProgram>, Option<engine::Packs>), String> {
        let mut children = Vec::new();
        let native = std::mem::take(&mut self.native);
        let mut packs = None;
        for child in native {
            let packs = match &mut packs {
                Some(packs) => packs,
                packs => packs.insert(engine::Packs::new()?),
            };
            let (program, args) = packs.add(engine::Pack {
                artifact: &self.package.root().join(&child.name),
                name: child.name.clone(),
                module: child.module,
                grants: child.grants,
                c: &child.c,
            })?;
            children.push(NamedProgram {
                name: child.name,
                program,
                args,
            });
        }
        let node = crate::node::node_program().to_string_lossy();
        for (name, words) in std::mem::take(&mut self.commands) {
            children.push(NamedProgram {
                name,
                program: node.clone().into_owned(),
                args: words,
            });
        }
        Ok((children, packs))
    }

    fn case(
        &self,
        case: &Case,
        program: &PreparedTest,
        children: &[NamedProgram],
        property: Option<Rc<RefCell<PropertyEngine>>>,
        mut done: &mut dyn FnMut(CaseRun),
    ) -> Result<(), String> {
        // A unit test has no host, so neither directory nor children.
        let here = self.package.built[case.program].here;
        let (cwd, children) = if here {
            (self.package.root().to_path_buf(), children.to_vec())
        } else {
            let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
            (cwd, Vec::new())
        };
        let mut grants = Grants::with_limits(case.limits.iter().cloned());
        grants.consent = self.consent.clone();
        let setup = HostSetup {
            grants,
            limits: self.limits.into(),
            args: Vec::new(),
            program: case.name.clone(),
        };
        let environment = TestEnvironment {
            cwd,
            program: case.name.clone(),
            children,
        };
        let mut runner =
            NativeBodyRunner::new(program.clone(), case.test.clone(), environment, setup);
        if self.durable {
            runner = runner.isolating_steps();
        }
        let _span = hd_base::trace::span("case", || {
            let slug = case.test.snapshot.as_ref().map_or("", |s| &s.slug);
            format!("{} {slug}", case.name)
        });
        hd_host::testing::execute_case(&case.test, &mut runner, property, &mut done)
    }
}

/// The program of `native`, whose code the program `hd` made.
#[allow(unsafe_code)]
fn loaded(engine: &TestEngine, native: &Native) -> Result<TestModule, String> {
    // SAFETY: the image is one that hd made in this process.
    unsafe { engine.load(native) }
}

fn case(r: &mut Reader<'_>, package: &Package) -> Case {
    let program = r.u32() as usize;
    let (test, init) = (r.u32(), r.u32());
    let (kind, expect_panic) = (r.str().to_owned(), text(r));
    let seed = flag(r).then(|| r.u64().cast_signed());
    let shrink_fresh = flag(r);
    let temp_dir = Some(PathBuf::from(r.str()));
    let name = r.str().to_owned();
    let limits = limits(r);
    let snapshot = Snapshot {
        root: package.root().to_path_buf(),
        folder: r.str().to_owned(),
        regressions: r.str().to_owned(),
        slug: r.str().to_owned(),
        update: flag(r),
    };
    let frames = package.built.get(program);
    Case {
        program,
        name,
        limits,
        test: TestCase {
            test,
            init,
            kind,
            expect_panic,
            frames: frames.map_or_default(|built| Arc::clone(&built.classes)),
            temp_dir,
            seed,
            shrink_fresh,
            snapshot: Some(snapshot),
        },
    }
}

/// Tells of the case at `place` that ended, or of a row of it.
fn put_ended(tell: &Tell, place: usize, c: &CaseRun) {
    tell.event(CASE, |w| {
        w.u32(u32::try_from(place).unwrap_or(u32::MAX));
        w.u8(c.row.is_some().into());
        if let Some((row, rows)) = c.row {
            w.u32(row);
            w.u32(rows);
        }
        w.u64(c.status.cast_unsigned());
        w.u8(c.trapped.into());
        w.str(&c.stderr);
        for text in [
            &c.failure,
            &c.skipped,
            &c.input,
            &c.shrink,
            &c.overruns,
            &c.notice,
        ] {
            put_text(w, text.as_deref());
        }
        w.u8(c.panic.is_some().into());
        if let Some(panic) = &c.panic {
            w.str(&panic.category);
            w.str(&panic.message);
        }
        w.len_of(&c.frames);
        for &(function, offset) in &c.frames {
            w.u32(function);
            w.u32(offset);
        }
        let snapshots: Vec<&str> = c.snapshots.iter().map(|r| r.text.as_str()).collect();
        put_texts(w, &snapshots);
    });
}
