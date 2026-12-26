//! The user's program, which a command runs last. The program `hd` says how
//! to run it (`exec`), and ends; the launcher then runs it with the streams,
//! the signals and the process of `hd`, and ends as it does
//! (`cli.exit.program`).
//!
//! Where the program `hd` runs on Node, `hd --launcher` answered it, so the
//! `hd` that started Node reads from a file what to run ([`Handed`]).
//!
//! cost: on Wasmtime nothing beside the run itself; on Node the module once
//! to a file and back.

#[cfg(not(feature = "wasmtime"))]
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use hd_base::wire::{Reader, Writer};
use hd_driver::diagnostics::encode;
use hd_project::Grant;
use hd_run::{HostSetup, RunEnd};

use super::build::{Module, engine, kept};
use super::durable;
use super::{text, whole};
use crate::disk::Program;
use crate::engine::{EngineKind, ProgramLimits};
use crate::node::{self, CLibrary, HostProvider, ProviderSource};
use crate::report::{Diag, Reporter};
use crate::{caps, level_of};

/// How to run a program.
pub(crate) struct Setup {
    /// What its `Args.program` returns.
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    pub(crate) engine: EngineKind,
    /// Whether its module is optimized (`cli.profile.pipeline.one`).
    pub(crate) optimized: bool,
    /// Its package's grants, whose paths are relative to `directory`, and
    /// those of `--cap`.
    pub(crate) table: Vec<(String, Grant)>,
    pub(crate) directory: Option<PathBuf>,
    pub(crate) flags: Vec<(String, Grant)>,
    pub(crate) limits: ProgramLimits,
    /// Where `--profile` writes.
    pub(crate) profile: Option<PathBuf>,
    pub(crate) reporter: Reporter,
}

/// A program that is ready to run.
pub(crate) struct Next {
    pub(crate) host: HostSetup,
    pub(crate) engine: EngineKind,
    pub(crate) optimized: bool,
    pub(crate) profile: Option<PathBuf>,
    pub(crate) reporter: Reporter,
    pub(crate) module: Module,
    pub(crate) providers: Vec<HostProvider>,
    pub(crate) c: Vec<CLibrary>,
    pub(crate) durable: Option<durable::Held>,
}

fn grants(r: &mut Reader<'_>) -> Result<Vec<(String, Grant)>, String> {
    (0..r.count())
        .map(|_| {
            let key = r.str().to_owned();
            let grant = match r.u8() {
                0 => Grant::All,
                1 => Grant::Deny,
                2 => Grant::Scopes((0..r.count()).map(|_| r.str().to_owned()).collect()),
                _ => return Err("a malformed grant".to_owned()),
            };
            Ok((key, grant))
        })
        .collect()
}

/// Where the providers of a program's package host traits are.
enum Hosts {
    /// In the packages of a loaded program, if it has one.
    Program(Option<Arc<Program>>),
    /// The C libraries of an installed program.
    Copied(Vec<CLibrary>),
}

impl Hosts {
    fn read(r: &mut Reader<'_>) -> Result<Hosts, String> {
        Ok(match r.u8() {
            0 => Hosts::Program(None),
            1 => {
                let at = usize::try_from(r.u64()).unwrap_or(usize::MAX);
                Hosts::Program(Some(kept().program(at)?))
            }
            _ => Hosts::Copied(
                (0..r.count())
                    .map(|_| CLibrary {
                        module: r.str().to_owned(),
                        name: r.str().to_owned(),
                        package: r.str().to_owned(),
                        triple: r.str().to_owned(),
                        path: r.str().into(),
                    })
                    .collect(),
            ),
        })
    }

    fn source(&self) -> ProviderSource<'_> {
        match self {
            Hosts::Program(program) => ProviderSource::Package(program.as_deref()),
            Hosts::Copied(libraries) => ProviderSource::Installed(libraries),
        }
    }
}

impl Setup {
    fn read(r: &mut Reader<'_>) -> Result<Setup, String> {
        let program = r.str().to_owned();
        let args = (0..r.count()).map(|_| r.str().to_owned()).collect();
        let engine = engine(r)?;
        let optimized = r.u8() == 1;
        let table = grants(r)?;
        let directory = text(r).map(PathBuf::from);
        let flags = grants(r)?;
        let limits = ProgramLimits {
            wall_ms: (r.u8() == 1).then(|| r.u64()),
        };
        let profile = text(r).map(PathBuf::from);
        let mut reporter = Reporter::stderr(r.u8() == 1);
        reporter.errors = usize::try_from(r.u64()).unwrap_or(usize::MAX);
        reporter.warnings = usize::try_from(r.u64()).unwrap_or(usize::MAX);
        Ok(Setup {
            program,
            args,
            engine,
            optimized,
            table,
            directory,
            flags,
            limits,
            profile,
            reporter,
        })
    }

    /// The host that the program gets. A path of `--cap` is relative to the
    /// directory that the program starts in.
    fn host(&self) -> HostSetup {
        let here = std::env::current_dir().unwrap_or_default();
        let directory = self.directory.as_deref().unwrap_or(&here);
        HostSetup {
            grants: caps::grants(&self.table, directory, &self.flags),
            limits: self.limits.into(),
            args: self.args.clone(),
            program: self.program.clone(),
        }
    }
}

/// Makes the program that the command runs ready, or says why it does not
/// start.
pub(super) fn exec(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let asked = r.blob();
    let setup = Setup::read(&mut Reader::new(asked))?;
    let module = usize::try_from(r.u64()).unwrap_or(usize::MAX);
    let hosts = Hosts::read(r)?;
    // The directory it starts in, when that is not the command's own.
    let start = text(r);
    let entry = (r.u8() == 1).then(|| durable::Entry {
        root: r.str().into(),
        package: text(r).map(PathBuf::from),
        file: r.str().to_owned(),
    });
    whole(r)?;
    let module = kept().take(module)?;
    // The program `hd` has nothing left to do in its own directory.
    if let Some(start) = start {
        std::env::set_current_dir(start).map_err(|e| format!("{start}: {e}"))?;
    }
    let mut next = match ready(setup, module, hosts.source())? {
        Ok(next) => next,
        Err(refusal) => {
            let mut out = encode(&[refusal]);
            out.push(0);
            return Ok(out);
        }
    };
    let mut out = Writer::default();
    out.bytes.extend(encode(&[]));
    out.u8(entry.is_some().into());
    // A durable run is published, and holds its lock, before the program
    // makes its first host call.
    if let Some(entry) = entry {
        let (id, held) = durable::start(&next, entry)?;
        out.str(&id);
        next.durable = Some(held);
    }
    match HANDED.get() {
        Some(file) => std::fs::write(file, Handed::bytes(asked, &next))
            .map_err(|e| format!("{}: {e}", file.display()))?,
        None => last(next),
    }
    Ok(out.bytes)
}

/// Has `next` run once the program `hd` has ended.
pub(super) fn last(next: Next) {
    *NEXT.lock().unwrap_or_else(PoisonError::into_inner) = Some(next);
}

/// `module` with the providers of its package host traits, or the refusal of
/// one that has none.
pub(crate) fn ready(
    setup: Setup,
    module: Module,
    source: ProviderSource<'_>,
) -> Result<Result<Next, Diag>, String> {
    let metadata = hd_host_abi::schema::module_metadata(&module.wasm)
        .map_err(|e| format!("the built host contract: {e}"))?;
    let contract = metadata.contract.filter(|c| !c.interfaces.is_empty());
    let host = setup.host();
    let selected = node::select(
        setup.engine,
        contract.as_ref(),
        &metadata.c_tables,
        source,
        &host.grants,
    );
    Ok(match selected {
        Ok((providers, c)) => Ok(Next {
            host,
            engine: setup.engine,
            optimized: setup.optimized,
            profile: setup.profile,
            reporter: setup.reporter,
            module,
            providers,
            c,
            durable: None,
        }),
        Err(refusal) => Err(refusal.diag()),
    })
}

/// The program that the launcher runs once the program `hd` has ended.
static NEXT: Mutex<Option<Next>> = Mutex::new(None);

/// In `hd --launcher`, the file for the `hd` that runs it.
static HANDED: OnceLock<PathBuf> = OnceLock::new();

/// Hands what the command runs last over in `file`.
pub(crate) fn hand_over(file: PathBuf) {
    let _ = HANDED.set(file);
}

/// What the command runs last, if it runs a program.
#[cfg(feature = "wasmtime")]
pub(crate) fn next() -> Option<Next> {
    NEXT.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// What [`HANDED`] holds: the directory, how to run the program, its
/// JavaScript providers and its module. No build that needs it has Wasmtime,
/// so there is no image, no C library and no durable run.
pub(crate) struct Handed;

impl Handed {
    fn bytes(asked: &[u8], next: &Next) -> Vec<u8> {
        let mut out = Writer::default();
        let here = std::env::current_dir().unwrap_or_default();
        out.str(&here.to_string_lossy());
        out.blob(asked);
        out.len_of(&next.providers);
        for provider in &next.providers {
            out.str(&provider.module);
            out.str(&provider.grant_path);
            out.str(&provider.path.to_string_lossy());
        }
        out.blob(&next.module.wasm);
        out.bytes
    }

    /// What `file` holds, which is then removed; none for a command that runs
    /// no program.
    #[cfg(not(feature = "wasmtime"))]
    pub(crate) fn next(file: &Path) -> Result<Option<Next>, String> {
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        let _ = std::fs::remove_file(file);
        let mut r = Reader::new(&bytes);
        let here = r.str();
        std::env::set_current_dir(here).map_err(|e| format!("{here}: {e}"))?;
        let mut asked = Reader::new(r.blob());
        let setup = Setup::read(&mut asked)?;
        let providers = (0..r.count())
            .map(|_| HostProvider {
                module: r.str().to_owned(),
                grant_path: r.str().to_owned(),
                path: r.str().into(),
            })
            .collect();
        let module = Module::wasm(r.blob().to_vec());
        whole(&r)?;
        Ok(Some(Next {
            host: setup.host(),
            engine: setup.engine,
            optimized: setup.optimized,
            profile: setup.profile,
            reporter: setup.reporter,
            module,
            providers,
            c: Vec::new(),
            durable: None,
        }))
    }
}

impl Next {
    /// Runs the program, and ends with its status. A panic's location follows
    /// the host's `panic:` line, as a test's report does
    /// (`flow.panic.report`).
    pub(crate) fn run(self) -> ExitCode {
        // What the build made reaches the disk beside the program.
        crate::publish_beside();
        let mut reporter = self.reporter;
        let ended = crate::engine::run(
            self.engine,
            level_of(self.optimized),
            match &self.module.native {
                Some(native) => hd_run::artifact::Image::Native(native),
                None => hd_run::artifact::Image::Wasm(&self.module.wasm),
            },
            &self.host,
            (&self.providers, &self.c),
            self.profile.as_deref(),
            self.durable.as_ref().map(|held| &held.engine),
        );
        let resumed = self.durable.filter(|held| held.resumed);
        // A divergence is the resume's refusal, however the program then
        // ended (`cli.resume.diverged`).
        if let Some(why) = resumed.as_ref().and_then(durable::Held::diverged) {
            return reporter.refuse(&why);
        }
        let ended = match ended {
            Ok(ended) => ended,
            // What a run refuses once it has its journal.
            Err(why) if resumed.is_some() => return reporter.refuse(&why),
            Err(why) => return reporter.fail(&why),
        };
        match ended.report(|text| eprint!("{text}")) {
            Ok(code) => {
                if let RunEnd::Panic { frames, .. } = ended {
                    print_frames(&self.module.wasm, &frames);
                }
                reporter.finish(code)
            }
            Err(why) => reporter.fail(&why),
        }
    }
}

/// Where a program panicked, from the positions in its module.
fn print_frames(wasm: &[u8], trap: &[(u32, u32)]) {
    if trap.is_empty() {
        return;
    }
    let Ok(table) = hd_run::frames::LineTable::parse(wasm) else {
        return;
    };
    for line in crate::test_cmd::collapse(&table.resolved_lines(trap)) {
        eprintln!("    {line}");
    }
    if let Some(local) = table.fallback(trap) {
        eprintln!("    {}", crate::test_cmd::fallback_note(local));
    }
}
