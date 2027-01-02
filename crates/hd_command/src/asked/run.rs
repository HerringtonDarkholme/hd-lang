//! The user's program, which a command runs last. The program `hd` says how
//! to run it (`exec`), and ends; the launcher then runs it with the streams,
//! the signals and the process of `hd`, and ends as it does
//! (`cli.exit.program`).
//!
//! cost: nothing beside the run itself.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;

use hd_base::wire::{Reader, Writer};
use hd_run::{Consent, Grants, HostSetup, Limit, RunEnd};

use super::build::{Module, engine, kept};
use super::{flag, strings, text, whole};
use crate::engine::{EngineKind, ProgramLimits};
use crate::node::CLibrary;

/// What the command reported before its program began, and whether as JSON
/// lines.
#[derive(Clone, Copy)]
struct Said {
    json: bool,
    errors: u64,
    warnings: u64,
}

/// A program that is ready to run.
pub(crate) struct Next {
    pub(crate) host: HostSetup,
    pub(crate) engine: EngineKind,
    /// Where `--profile` writes, and the samples.
    profile: Option<(String, hd_host::Samples)>,
    said: Said,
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
    let profile = text(r).map(|path| (path.to_owned(), hd_host::Samples::default()));
    let site = text(r).map(PathBuf::from);
    let said = Said {
        json: flag(r),
        errors: r.u64(),
        warnings: r.u64(),
    };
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
        said,
        module,
        c,
    })
}

/// Makes the program that the command runs ready: it takes the kept module and
/// hands `Next` over, so it runs inline.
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
    super::Dispatch::Now(exec_ready(&asked, module, c, start.as_deref()))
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
    *crate::lock(&NEXT) = Some(next);
    Ok(Vec::new())
}

/// The program that the launcher runs once the program `hd` has ended.
static NEXT: Mutex<Option<Next>> = Mutex::new(None);

/// What the command runs last, if it runs a program.
pub(crate) fn next() -> Option<Next> {
    crate::lock(&NEXT).take()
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
        crate::engine::run(
            self.engine,
            &self.module,
            &self.host,
            self.site.take().map(crate::node::Scratch),
            &self.c,
            self.profile.as_ref().map(|(_, samples)| samples),
            engine,
        )
    }

    /// Says how the program ended, and gives its status. The program `hd` words
    /// what follows the host's `panic:` line, as a test's report does
    /// (`flow.panic.report`), what its engine could not do, and the summary of
    /// `--format json`.
    ///
    /// cost: nothing for a program that ends by itself, unless a flag asks for
    /// more; else a start of the program `hd`.
    fn report(self, ended: Result<RunEnd, String>) -> u8 {
        let ended = ended.and_then(|ended| {
            let status = ended.report(|text| eprint!("{text}"))?;
            Ok((ended, status))
        });
        let (trap, status, failure) = match ended {
            Ok((RunEnd::Panic { frames, .. }, status)) => (frames, status, None),
            Ok((_, status)) => (Vec::new(), status, None),
            Err(why) => (Vec::new(), crate::HD_FAILURE, Some(why)),
        };
        let profile = self.profile.as_ref().filter(|_| failure.is_none());
        if trap.is_empty() && !self.said.json && failure.is_none() && profile.is_none() {
            return status;
        }
        let mut out = Writer::default();
        out.u8(self.said.json.into());
        out.u64(self.said.errors);
        out.u64(self.said.warnings);
        out.u8(status);
        super::put_text(&mut out, failure.as_deref());
        out.len_of(&trap);
        for (function, offset) in &trap {
            out.u32(*function);
            out.u32(*offset);
        }
        let tables = self.tables(!trap.is_empty(), profile.is_some());
        let (lines, names) = tables.unwrap_or_else(|why| {
            eprintln!("warning: cannot read the tables of the program: {why}");
            Default::default()
        });
        put_sections(&mut out, &lines);
        super::put_text(&mut out, profile.map(|(path, _)| path.as_str()));
        if let Some((_, samples)) = profile {
            out.str(&self.host.program);
            samples.write(&mut out);
        }
        put_sections(&mut out, &names);
        *crate::lock(&ENDED) = out.bytes;
        crate::launcher::again("--epilogue").unwrap_or_else(|why| {
            eprintln!("error: {}", failure.as_ref().unwrap_or(&why));
            status
        })
    }

    /// The sections of the module that name the places of a panic's frames, and
    /// those that name its functions, where each is asked for.
    fn tables(&self, lines: bool, names: bool) -> Result<(Sections, Sections), String> {
        if !lines && !names {
            return Ok(Default::default());
        }
        let module = self.module.full_metadata()?;
        let (mut of_lines, mut of_names) = (Sections::new(), Sections::new());
        if lines {
            let found = hd_run::line_sections(&module, &LINE_TABLE)?;
            of_lines.extend(found.into_iter().map(|(id, body)| (id, body.into_owned())));
        }
        if names {
            let found = hd_run::sections_of(&module, &[2], &FUNCTION_NAMES)?;
            of_names.extend(found.into_iter().map(|(id, body)| (id, body.to_vec())));
        }
        Ok((of_lines, of_names))
    }
}

type Sections = Vec<(u8, Vec<u8>)>;

/// The sections that name a panic's frames.
const LINE_TABLE: [&str; 2] = ["hd.lines", "hd.positions"];
/// The sections that name functions.
const FUNCTION_NAMES: [&str; 3] = ["name", "hd.names", "hd.positions"];

/// Sections as `read_section` of `selfhost/src/host_abi/sections.hd` reads
/// each.
fn put_sections(out: &mut Writer, sections: &[(u8, Vec<u8>)]) {
    out.len_of(sections);
    for (id, body) in sections {
        out.u8(*id);
        out.blob(body);
    }
}

/// How the program ended, for the program `hd` that starts again to say it.
static ENDED: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// The job `ended`.
pub(super) fn ended() -> Vec<u8> {
    std::mem::take(&mut *crate::lock(&ENDED))
}
