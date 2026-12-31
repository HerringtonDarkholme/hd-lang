//! The user's program, which a command runs last. The program `hd` says how
//! to run it (`exec`), and ends; the launcher then runs it with the streams,
//! the signals and the process of `hd`, and ends as it does
//! (`cli.exit.program`).
//!
//! Where the program `hd` runs on Node, `hd --launcher` answered it, so the
//! `hd` that started Node reads from a file what to run ([`Handed`]).
//!
//! cost: on `native` nothing beside the run itself; on Node the module once
//! to a file and back.

#[cfg(not(feature = "native"))]
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Mutex, OnceLock};

use hd_base::wire::{Reader, Writer};
use hd_driver::diagnostics::Diag;
use hd_run::{Consent, Grants, HostSetup, Limit, RunEnd};

use super::build::{Module, engine, kept};
use super::durable;
use super::{flag, strings, text, whole};
use crate::engine::{EngineKind, ProgramLimits};
use crate::node::CLibrary;

/// Where a program that ran writes how it ended, on standard error, whose
/// standard output is its own (`cli.json.run.program`): text lines, or with
/// `--format json` JSON lines (`cli.json.run`), worded by `selfhost/src/diag`
/// on the `driver` stage.
pub(crate) struct Reporter {
    pub(crate) json: bool,
    pub(crate) errors: usize,
    pub(crate) warnings: usize,
}

impl Reporter {
    pub(crate) fn stderr(json: bool) -> Reporter {
        Reporter {
            json,
            errors: 0,
            warnings: 0,
        }
    }

    fn diag(&mut self, d: &Diag) {
        if d.is_error() {
            self.errors += 1;
        } else {
            self.warnings += 1;
        }
        eprint!(
            "{}",
            crate::selfhost::diag_lines(std::slice::from_ref(d), self.json)
        );
    }

    /// An error with no code, such as a rejected command line, and the end
    /// of the command with status 101 (`cli.exit.hd-failure`).
    pub(crate) fn fail(&mut self, message: &str) -> ExitCode {
        self.diag(&Diag::error(None, message));
        self.finish(crate::HD_FAILURE)
    }

    /// The end of a durable run that is refused (`cli.resume.refused`).
    pub(crate) fn refuse(&mut self, message: &str) -> ExitCode {
        self.diag(&Diag::error(None, message));
        self.finish(1)
    }

    /// The end of the command: in JSON mode its summary
    /// (`cli.json.summary.command-result`), then `status`.
    pub(crate) fn finish(&self, status: u8) -> ExitCode {
        if self.json {
            eprint!(
                "{}",
                crate::selfhost::summary_line(self.errors, self.warnings, [0; 3], status)
            );
        }
        ExitCode::from(status)
    }
}

/// A program that is ready to run.
pub(crate) struct Next {
    pub(crate) host: HostSetup,
    pub(crate) engine: EngineKind,
    /// Where `--profile` writes.
    pub(crate) profile: Option<PathBuf>,
    pub(crate) reporter: Reporter,
    pub(crate) module: Module,
    /// On Node, the directory that the program `hd` made for the run
    /// (`selfhost/src/command/node.hd`).
    pub(crate) site: Option<PathBuf>,
    pub(crate) c: Vec<CLibrary>,
    pub(crate) durable: Option<durable::Held>,
}

/// What a program may do, as the program `hd` resolved it
/// (`selfhost/src/command/limits.hd`), and the package host traits whose
/// providers its engine may load.
pub(crate) fn grants(r: &mut Reader<'_>) -> Grants {
    let limits = limits(r);
    let mut grants = Grants::with_limits(limits);
    grants.consent = consent(r);
    grants
}

/// The limit of each host trait that has one.
pub(crate) fn limits(r: &mut Reader<'_>) -> Vec<(String, Limit)> {
    (0..r.count())
        .map(|_| {
            let key = r.str().to_owned();
            let limit = if r.u8() == 0 {
                Limit::Deny
            } else {
                Limit::Entries(strings(r))
            };
            (key, limit)
        })
        .collect()
}

pub(crate) fn consent(r: &mut Reader<'_>) -> Consent {
    (0..r.count())
        .map(|_| (r.str().to_owned(), flag(r)))
        .collect()
}

/// The C libraries that the program `hd` chose.
pub(crate) fn libraries(r: &mut Reader<'_>) -> Vec<CLibrary> {
    (0..r.count())
        .map(|_| CLibrary {
            module: r.str().to_owned(),
            name: r.str().to_owned(),
            package: r.str().to_owned(),
            triple: r.str().to_owned(),
            path: r.str().into(),
        })
        .collect()
}

/// Reads how to run the program, with `module` and the C libraries `c`, ready
/// to run.
pub(super) fn read_next(
    r: &mut Reader<'_>,
    module: Module,
    c: Vec<CLibrary>,
) -> Result<Next, String> {
    let program = r.str().to_owned();
    let args = strings(r);
    let engine = engine(r)?;
    let grants = grants(r);
    let limits = ProgramLimits {
        wall_ms: flag(r).then(|| r.u64()),
    };
    let profile = text(r).map(PathBuf::from);
    let site = text(r).map(PathBuf::from);
    let mut reporter = Reporter::stderr(flag(r));
    reporter.errors = usize::try_from(r.u64()).unwrap_or(usize::MAX);
    reporter.warnings = usize::try_from(r.u64()).unwrap_or(usize::MAX);
    Ok(Next {
        host: HostSetup {
            grants,
            limits: limits.into(),
            args,
            program,
        },
        engine,
        profile,
        site,
        reporter,
        module,
        c,
        durable: None,
    })
}

/// Makes the program that the command runs ready. Plain in-process runs only
/// take the kept module and hand `Next` over, so they run inline; durable
/// starts boot `durable.wasm` and Node hands off to disk, so they run on a
/// worker thread.
pub(super) fn dispatch_exec(r: &mut Reader<'_>) -> super::Dispatch {
    let asked = r.blob().to_vec();
    let module = super::number(r);
    let c = libraries(r);
    // The directory it starts in, when that is not the command's own.
    let start = text(r).map(str::to_owned);
    let durable = flag(r).then(|| (r.str().to_owned(), r.blob().to_vec()));
    if let Err(why) = whole(r) {
        return super::Dispatch::Now(Err(why));
    }
    if durable.is_none() && HANDED.get().is_none() {
        super::Dispatch::Now(exec_ready(&asked, module, c, start.as_deref(), None))
    } else {
        super::Dispatch::Later(Box::new(move || {
            exec_ready(&asked, module, c, start.as_deref(), durable)
        }))
    }
}

fn exec_ready(
    asked: &[u8],
    module: usize,
    c: Vec<CLibrary>,
    start: Option<&str>,
    durable: Option<(String, Vec<u8>)>,
) -> Result<Vec<u8>, String> {
    let module = kept().take(module)?;
    // The program `hd` has nothing left to do in its own directory.
    if let Some(start) = start {
        std::env::set_current_dir(start).map_err(|e| format!("{start}: {e}"))?;
    }
    let mut next = read_next(&mut Reader::new(asked), module, c)?;
    let mut out = Writer::default();
    out.u8(durable.is_some().into());
    // A durable run is published, and holds its lock, before the program
    // makes its first host call.
    if let Some((root, config)) = durable {
        let (id, held) = durable::start(&next, &root, &config)?;
        out.str(&id);
        next.durable = Some(held);
    }
    match HANDED.get() {
        Some(file) => std::fs::write(file, handed_bytes(asked, &next))
            .map_err(|e| format!("{}: {e}", file.display()))?,
        None => last(next),
    }
    Ok(out.bytes)
}

/// Has `next` run once the program `hd` has ended.
pub(super) fn last(next: Next) {
    *crate::lock(&NEXT) = Some(next);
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
#[cfg(feature = "native")]
pub(crate) fn next() -> Option<Next> {
    crate::lock(&NEXT).take()
}

/// What [`HANDED`] holds: the directory, how to run the program and its
/// module. No build that needs it has hd's own engine, so there is no image,
/// no C library and no durable run.
fn handed_bytes(asked: &[u8], next: &Next) -> Vec<u8> {
    let mut out = Writer::default();
    let here = std::env::current_dir().unwrap_or_default();
    out.str(&here.to_string_lossy());
    out.blob(asked);
    out.blob(&next.module.wasm);
    out.bytes
}

#[cfg(not(feature = "native"))]
pub(crate) struct Handed;

#[cfg(not(feature = "native"))]
impl Handed {
    /// What `file` holds, which is then removed; none for a command that runs
    /// no program.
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
        let asked = r.blob();
        let module = Module::wasm(r.blob().to_vec());
        whole(&r)?;
        Ok(Some(read_next(
            &mut Reader::new(asked),
            module,
            Vec::new(),
        )?))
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
            match &self.module.native {
                Some(native) => hd_run::artifact::Image::Native(native),
                None if self.module.linked => hd_run::artifact::Image::Linked(&self.module.wasm),
                None => hd_run::artifact::Image::Wasm(&self.module.wasm),
            },
            &self.host,
            self.site.map(crate::node::Scratch),
            &self.c,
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
                    match self.module.full_metadata() {
                        Ok(wasm) => eprint!("{}", crate::selfhost::frame_lines(&wasm, &frames)),
                        Err(why) => eprintln!("warning: cannot read panic line table: {why}"),
                    }
                }
                reporter.finish(code)
            }
            Err(why) => reporter.fail(&why),
        }
    }
}
