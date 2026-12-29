//! Hands off the user's program from `hd` to the engine once `hd` finishes
//! (`cli.exit.program`). On Node (`hd --launcher`), passes it via a temp file.

#[cfg(not(feature = "wasmtime"))]
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Mutex, OnceLock};

use hd_base::wire::{Reader, Writer};
use hd_run::{Consent, Grants, HostSetup, Limit, RunEnd};

use super::build::{Module, engine, kept};
use super::durable;
use super::{flag, strings, text, whole};
use crate::engine::{EngineKind, ProgramLimits};
use crate::level_of;
use crate::node::CLibrary;

/// Writes how a launched program ended on stderr (`cli.json.run`, `cli.json.run.program`).
pub(crate) struct EndReport {
    pub(crate) json: bool,
    pub(crate) errors: usize,
    pub(crate) warnings: usize,
}

impl EndReport {
    pub(crate) fn stderr(json: bool) -> EndReport {
        EndReport {
            json,
            errors: 0,
            warnings: 0,
        }
    }

    fn end_with(&mut self, message: &str, status: u8) -> ExitCode {
        self.errors += 1;
        if self.json {
            let msg = hd_driver::diagnostics::quote(message);
            eprintln!(
                "{{\"kind\":\"diagnostic\",\"code\":null,\"severity\":\"error\",\"message\":{msg},\"file\":null,\"line\":null,\"column\":null}}"
            );
        } else {
            eprintln!("error: {message}");
        }
        self.finish(status)
    }

    pub(crate) fn fail(&mut self, message: &str) -> ExitCode {
        self.end_with(message, crate::HD_FAILURE)
    }

    pub(crate) fn refuse(&mut self, message: &str) -> ExitCode {
        self.end_with(message, 1)
    }

    pub(crate) fn finish(&self, status: u8) -> ExitCode {
        if self.json {
            eprintln!(
                "{{\"kind\":\"summary\",\"errors\":{},\"warnings\":{},\"passed\":0,\"failed\":0,\"ignored\":0,\"status\":{status}}}",
                self.errors, self.warnings
            );
        }
        ExitCode::from(status)
    }
}

pub(crate) struct Next {
    pub(crate) host: HostSetup,
    pub(crate) engine: EngineKind,
    pub(crate) optimized: bool,
    pub(crate) profile: Option<PathBuf>,
    pub(crate) reporter: EndReport,
    pub(crate) module: Module,
    pub(crate) site: Option<PathBuf>,
    pub(crate) c: Vec<CLibrary>,
    pub(crate) durable: Option<durable::Held>,
}

pub(crate) fn grants(r: &mut Reader<'_>) -> Grants {
    let mut grants = Grants::with_limits(limits(r));
    grants.consent = consent(r);
    grants
}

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

fn read_next(r: &mut Reader<'_>, module: Module, c: Vec<CLibrary>) -> Result<Next, String> {
    let program = r.str().to_owned();
    let args = strings(r);
    let engine = engine(r)?;
    let optimized = flag(r);
    let grants = grants(r);
    let limits = ProgramLimits {
        wall_ms: flag(r).then(|| r.u64()),
    };
    let profile = text(r).map(PathBuf::from);
    let site = text(r).map(PathBuf::from);
    let reporter = EndReport {
        json: flag(r),
        errors: usize::try_from(r.u64()).unwrap_or(usize::MAX),
        warnings: usize::try_from(r.u64()).unwrap_or(usize::MAX),
    };
    Ok(Next {
        host: HostSetup {
            grants,
            limits: limits.into(),
            args,
            program,
        },
        engine,
        optimized,
        profile,
        site,
        reporter,
        module,
        c,
        durable: None,
    })
}

pub(super) fn exec(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let asked = r.blob();
    let module = super::number(r);
    let c = libraries(r);
    let start = text(r);
    let entry = flag(r).then(|| durable::Entry {
        root: r.str().into(),
        package: text(r).map(PathBuf::from),
        file: r.str().to_owned(),
    });
    whole(r)?;
    let module = kept().take(module)?;
    if let Some(start) = start {
        std::env::set_current_dir(start).map_err(|e| format!("{start}: {e}"))?;
    }
    let mut next = read_next(&mut Reader::new(asked), module, c)?;
    let mut out = Writer::default();
    out.u8(entry.is_some().into());
    if let Some(entry) = entry {
        let (id, held) = durable::start(&next, entry)?;
        out.str(&id);
        next.durable = Some(held);
    }
    match HANDED.get() {
        Some(file) => {
            let mut handed = Writer::default();
            handed.str(
                &std::env::current_dir()
                    .unwrap_or_default()
                    .to_string_lossy(),
            );
            handed.blob(asked);
            handed.blob(&next.module.wasm);
            std::fs::write(file, handed.bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        None => last(next),
    }
    Ok(out.bytes)
}

pub(super) fn last(next: Next) {
    *crate::lock(&NEXT) = Some(next);
}

static NEXT: Mutex<Option<Next>> = Mutex::new(None);
static HANDED: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn hand_over(file: PathBuf) {
    let _ = HANDED.set(file);
}

#[cfg(feature = "wasmtime")]
pub(crate) fn next() -> Option<Next> {
    crate::lock(&NEXT).take()
}

#[cfg(not(feature = "wasmtime"))]
pub(crate) struct Handed;

#[cfg(not(feature = "wasmtime"))]
impl Handed {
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
    pub(crate) fn run(self) -> ExitCode {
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
            self.site.map(crate::node::Scratch),
            &self.c,
            self.profile.as_deref(),
            self.durable.as_ref().map(|held| &held.engine),
        );
        let resumed = self.durable.filter(|held| held.resumed);
        if let Some(why) = resumed.as_ref().and_then(durable::Held::diverged) {
            return reporter.refuse(&why);
        }
        let ended = match ended {
            Ok(ended) => ended,
            Err(why) if resumed.is_some() => return reporter.refuse(&why),
            Err(why) => return reporter.fail(&why),
        };
        match ended.report(|text| eprint!("{text}")) {
            Ok(code) => {
                if let RunEnd::Panic { frames, .. } = ended {
                    eprint!(
                        "{}",
                        crate::selfhost::frame_lines(&self.module.wasm, &frames)
                    );
                }
                reporter.finish(code)
            }
            Err(why) => reporter.fail(&why),
        }
    }
}
