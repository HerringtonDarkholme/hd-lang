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
use hd_run::{Consent, Grants, HostSetup, Limit, RunEnd};

use super::build::{Module, engine, kept};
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

    fn error(&mut self, message: &str) {
        self.errors += 1;
        eprint!("{}", crate::selfhost::error_line(message, self.json));
    }

    /// An error with no code, such as a rejected command line, and the end
    /// of the command with status 101 (`cli.exit.hd-failure`).
    pub(crate) fn fail(&mut self, message: &str) -> u8 {
        self.error(message);
        self.finish(crate::HD_FAILURE)
    }

    /// The end of the command: in JSON mode its summary
    /// (`cli.json.summary.command-result`), then `status`.
    pub(crate) fn finish(&self, status: u8) -> u8 {
        if self.json {
            eprint!(
                "{}",
                crate::selfhost::summary_line(self.errors, self.warnings, [0; 3], status)
            );
        }
        status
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
    })
}

/// Makes the program that the command runs ready. A run in this process only
/// takes the kept module and hands `Next` over, so it runs inline; one on Node
/// goes through the disk, so it runs on a worker thread.
pub(super) fn dispatch_exec(r: &mut Reader<'_>) -> super::Dispatch {
    let asked = r.blob().to_vec();
    let module = super::number(r);
    // Whether the program `hd` gives its code, and with checks of the time.
    let _ = r.u8();
    let c = libraries(r);
    // The directory it starts in, when that is not the command's own.
    let start = text(r).map(str::to_owned);
    if let Err(why) = whole(r) {
        return super::Dispatch::Now(Err(why));
    }
    if HANDED.get().is_none() {
        super::Dispatch::Now(exec_ready(&asked, module, c, start.as_deref()))
    } else {
        super::Dispatch::Later(Box::new(move || {
            exec_ready(&asked, module, c, start.as_deref())
        }))
    }
}

fn exec_ready(
    asked: &[u8],
    module: usize,
    c: Vec<CLibrary>,
    start: Option<&str>,
) -> Result<Vec<u8>, String> {
    let module = kept().take(module)?;
    // The program `hd` has nothing left to do in its own directory.
    if let Some(start) = start {
        std::env::set_current_dir(start).map_err(|e| format!("{start}: {e}"))?;
    }
    let next = read_next(&mut Reader::new(asked), module, c)?;
    match HANDED.get() {
        Some(file) => std::fs::write(file, handed_bytes(asked, &next))
            .map_err(|e| format!("{}: {e}", file.display()))?,
        None => *crate::lock(&NEXT) = Some(next),
    }
    Ok(Vec::new())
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
    /// Runs the program, and ends with its status.
    pub(crate) fn run(mut self) -> ExitCode {
        let ended = self.ended(None);
        ExitCode::from(self.report(ended))
    }

    /// The same for the guest of a durable run's `engine`, with the program
    /// `hd` around it. One that `resumed` fails where it cannot go on
    /// (`cli.resume.refused`).
    #[cfg(feature = "native")]
    pub(super) fn run_durable(
        mut self,
        engine: &crate::engine::DurableEngine,
        resumed: bool,
    ) -> Result<u8, String> {
        let mut ended = self.ended(Some(engine));
        if resumed {
            // A divergence is the resume's refusal, however the program then
            // ended (`cli.resume.diverged`).
            if let Some(why) = crate::lock(engine).diverged.take() {
                return Err(why);
            }
            ended = Ok(ended?);
        }
        Ok(self.report(ended))
    }

    fn ended(&mut self, engine: Option<&crate::engine::DurableEngine>) -> Result<RunEnd, String> {
        // What the build made reaches the disk beside the program.
        crate::publish_beside();
        crate::engine::run(
            self.engine,
            &self.module,
            &self.host,
            self.site.take().map(crate::node::Scratch),
            &self.c,
            self.profile.as_deref(),
            engine,
        )
    }

    /// Says how the program ended, and gives its status. A panic's location
    /// follows the host's `panic:` line, as a test's report does
    /// (`flow.panic.report`).
    fn report(mut self, ended: Result<RunEnd, String>) -> u8 {
        let ended = match ended {
            Ok(ended) => ended,
            Err(why) => return self.reporter.fail(&why),
        };
        match ended.report(|text| eprint!("{text}")) {
            Ok(code) => {
                if let RunEnd::Panic { frames, .. } = ended {
                    match self.module.full_metadata() {
                        Ok(wasm) => eprint!("{}", crate::selfhost::frame_lines(&wasm, &frames)),
                        Err(why) => eprintln!("warning: cannot read panic line table: {why}"),
                    }
                }
                self.reporter.finish(code)
            }
            Err(why) => self.reporter.fail(&why),
        }
    }
}
