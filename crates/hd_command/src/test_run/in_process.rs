//! Test cases on the engine in this process, in the threads of `hd`.

use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use hd_base::wire::Reader;
use hd_host::testing::{Talk, TestCase};
use hd_host::{
    EngineConfig, NamedProgram, NativeBodyRunner, PreparedTest, TestEngine, TestEnvironment,
    TestHostKind, TestModule,
};
use hd_run::artifact::Native;
use hd_run::{Consent, Grants, HostSetup, Limit};

use super::Tell;
use crate::asked::build::Module;
use crate::asked::run::{consent, grants, libraries, limits};
use crate::asked::{flag, talk};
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

/// One thread that runs cases, as they talk to the program `hd`.
#[derive(Clone)]
struct Worker(Rc<(Tell, mpsc::Receiver<Vec<u8>>)>);

impl Talk for Worker {
    fn tell(&mut self, message: Vec<u8>) {
        drop(self.0.0.0.send(message));
    }

    fn ask(&mut self, message: Vec<u8>) -> Result<Vec<u8>, String> {
        self.tell(message);
        talk::hear(&self.0.1).ok_or_else(|| "internal: the program `hd` ended".to_owned())
    }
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
        let count = u32::try_from(r.count()).unwrap_or(0);
        let cases = (0..count).map(|place| case(r, place)).collect();
        Ok(Run {
            package,
            durable,
            limits: ProgramLimits { wall_ms },
            consent,
            native,
            commands,
            cases,
        })
    }

    /// How many threads run the cases.
    pub(super) fn workers(&self) -> usize {
        crate::default_jobs().min(self.cases.len()).max(1)
    }

    /// Runs the cases, which are one queue in the order of the programs and
    /// their sources. Up to `jobs` workers share it by an atomic index, as in
    /// rayon's and Go's test runners: a package of many small test programs
    /// uses every worker (#2634), and a worker that drew a slow case does not
    /// keep cases that others could run (#2633). No case has a known duration
    /// to sort by.
    ///
    /// cost: one instance for each case.
    pub(super) fn go(
        mut self,
        tell: &Tell,
        answers: Vec<mpsc::Receiver<Vec<u8>>>,
    ) -> Result<(), String> {
        let config = EngineConfig {
            compilation_jobs: crate::default_jobs(),
            linked: true,
            ..EngineConfig::default()
        };
        let engine = TestEngine::new(config)?;
        let programs = self.prepared(&engine)?;
        let (children, _packs) = self.children()?;
        let taken = AtomicUsize::new(0);
        let (run, taken) = (&self, &taken);
        let (programs, children) = (&programs, &children);
        std::thread::scope(|scope| {
            let mut started = Vec::new();
            let mut failed = None;
            for (worker, answers) in (0..).zip(answers) {
                let tell = tell.clone();
                let worker = std::thread::Builder::new()
                    .stack_size(engine::worker_stack())
                    .spawn_scoped(scope, move || {
                        let talk = Worker(Rc::new((tell, answers)));
                        loop {
                            let place = taken.fetch_add(1, Ordering::Relaxed);
                            let Some(case) = run.cases.get(place) else {
                                return Ok(());
                            };
                            let program = programs[case.program]
                                .as_ref()
                                .ok_or("internal: a case of no program")?;
                            run.case(case, worker, &talk, program, children)?;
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
        let prepare = |(at, runs): (usize, bool)| {
            if !runs {
                return Ok(None);
            }
            let module = built[at].module.as_ref();
            let module = module.ok_or("internal: a case of no program")?;
            let compiled = loaded(engine, module.native()?)?;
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
    /// cost: one file for each program.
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
        worker: u32,
        talk: &Worker,
        program: &PreparedTest,
        children: &[NamedProgram],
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
        let test = TestCase {
            worker,
            ..case.test
        };
        let talk = Box::new(talk.clone());
        let mut runner = NativeBodyRunner::new(program.clone(), test, talk, environment, setup);
        if self.durable {
            runner = runner.isolating_steps();
        }
        let _span = hd_base::trace::span("case", || format!("{} {}", case.name, test.place));
        runner.run()
    }
}

/// The program of `native`, whose code the program `hd` made.
#[allow(unsafe_code)]
fn loaded(engine: &TestEngine, native: &Native) -> Result<TestModule, String> {
    // SAFETY: the image is one that hd made in this process.
    unsafe { engine.load(native) }
}

/// The case at `place` of the run.
fn case(r: &mut Reader<'_>, place: u32) -> Case {
    Case {
        program: r.u32() as usize,
        test: TestCase {
            worker: 0,
            place,
            test: r.u32(),
            init: r.u32(),
            table: flag(r),
            records: flag(r),
        },
        name: r.str().to_owned(),
        limits: limits(r),
    }
}
