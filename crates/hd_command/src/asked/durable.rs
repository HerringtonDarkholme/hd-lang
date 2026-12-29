//! Durable runs (`selfhost/src/durable`, `hd_stages::durable`): publishes a
//! run, lists/cancels runs, reads pinned providers, and resumes stopped runs.

use std::path::{Path, PathBuf};

use hd_base::wire::{Reader, Writer};
use hd_host_abi::schema::Contract;
use hd_run::durable::RunConfig;
use hd_run::durable::files::Files;
use hd_stages::durable::{Durable, Refused};

use super::build::Module;
use super::run::{self, EndReport, Next};
use super::{flag, whole};
use crate::engine::{DurableEngine, EngineKind};
use crate::node::CLibrary;

pub(crate) struct Entry {
    pub(crate) root: PathBuf,
    pub(crate) package: Option<PathBuf>,
    pub(crate) file: String,
}

pub(crate) struct Held {
    pub(crate) engine: DurableEngine,
    id: String,
    pub(super) resumed: bool,
}

impl Held {
    pub(super) fn diverged(&self) -> Option<String> {
        self.engine
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .diverged()
            .map(|why| format!("durable run {}: {why}", self.id))
    }
}

fn provider_identities(contract: Option<&Contract>, c: &[CLibrary]) -> Vec<String> {
    contract.map_or_else(Vec::new, |contract| {
        contract
            .interfaces
            .iter()
            .filter(|i| c.iter().any(|l| l.module == i.module))
            .map(|i| i.identity.to_string())
            .collect()
    })
}

fn stage() -> Result<Durable, String> {
    Ok(Durable::new(
        crate::selfhost::start_durable()?,
        Box::new(Files::default()),
    ))
}

pub(super) fn start(next: &Next, entry: Entry) -> Result<(String, Held), String> {
    let contract = hd_host_abi::schema::from_wasm(&next.module.wasm)
        .map_err(|e| format!("the built host contract: {e}"))?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let config = RunConfig {
        providers: provider_identities(contract.as_ref(), &next.c),
        program: next.host.program.clone(),
        profile: "default".into(),
        engine: next.engine.name().into(),
        grants: next.host.grants.clone(),
        time_limit_ms: next.host.limits.wall_ms,
        args: next.host.args.clone(),
        cwd: text(&cwd),
        package: entry.package.as_deref().map(text),
        entry: Some(entry.file),
    };
    let (id, engine) = stage()?
        .start(&text(&entry.root), next.module.wasm.clone(), &config)
        .map_err(|e| format!("the durable run cannot start: {e}"))?;
    Ok((
        id.clone(),
        Held {
            id,
            engine,
            resumed: false,
        },
    ))
}

pub(super) fn list(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let root = r.str();
    whole(r)?;
    stage()?.list(root).map_err(|e| e.to_string())
}

pub(super) fn cancel(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (root, id) = (r.str(), r.str());
    whole(r)?;
    stage()?.cancel(root, id).map_err(|e| e.to_string())
}

pub(super) fn pinned(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (root, id) = (r.str(), r.str());
    whole(r)?;
    let mut out = Writer::default();
    let found = stage()?
        .pinned(root, id)
        .map_err(|e| e.to_string())?
        .filter(|(c, _)| !c.providers.is_empty())
        .and_then(|(c, prog)| Some((c.entry?, c.package, c.grants, std::fs::read(prog).ok()?)));
    let Some((entry, package, grants, program)) = found else {
        out.u8(0);
        return Ok(out.bytes);
    };
    out.u8(1);
    super::put_text(&mut out, package.as_deref());
    out.str(&entry);
    super::build::put_said(&mut out, &program);
    let consent: Vec<_> = grants.consent.entries().collect();
    out.len_of(&consent);
    for (key, consents) in consent {
        out.str(key);
        out.u8(u8::from(!consents));
    }
    Ok(out.bytes)
}

pub(super) fn resume(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let (root, id) = (r.str(), r.str());
    let time_limit = flag(r).then(|| r.u64());
    let json = flag(r);
    let provided = match r.u8() {
        0 => None,
        1 => Some(Ok(run::libraries(r))),
        _ => Some(Err(r.str().to_owned())),
    };
    whole(r)?;
    let mut out = Writer::default();
    match resumed(root, id, provided, json) {
        Ok(mut next) => {
            if time_limit.is_some() {
                next.host.limits.wall_ms = time_limit;
            }
            run::last(next);
            out.u8(0);
        }
        Err(Refused::Missing) => out.u8(1),
        Err(Refused::Because(why)) => {
            out.u8(2);
            out.str(&why);
        }
    }
    Ok(out.bytes)
}

fn resumed(
    root: &str,
    id: &str,
    provided: Option<Result<Vec<CLibrary>, String>>,
    json: bool,
) -> Result<Next, Refused> {
    let mut stage = stage()?;
    let config = stage.open(root, id)?;
    let on = EngineKind::named(&config.engine)
        .filter(|e| *e != EngineKind::Node)
        .ok_or_else(|| {
            Refused::Because(format!(
                "it runs on the engine `{}`, which this hd does not have",
                config.engine
            ))
        })?;
    let program = std::mem::take(stage.program());
    let (mut c, mut optimized) = (Vec::new(), false);
    let providers = (|| -> Result<Vec<String>, String> {
        let meta = hd_host_abi::schema::module_metadata(&program)
            .map_err(|e| format!("the run's program is damaged: {e}"))?;
        optimized = meta.opt_level == hd_driver::OptLevel::Optimized;
        let contract = meta.contract.filter(|c| !c.interfaces.is_empty());
        if contract.is_some() {
            c = provided
                .ok_or("the run binds package host traits, and pins no entry to select them")??;
        }
        Ok(provider_identities(contract.as_ref(), &c))
    })();
    let engine = stage.go_on(providers)?;
    if let Err(e) = std::env::set_current_dir(&config.cwd) {
        return Err(Refused::Because(format!(
            "its working directory `{}`: {e}",
            config.cwd
        )));
    }
    Ok(Next {
        host: hd_run::HostSetup {
            grants: config.grants,
            limits: hd_run::Limits {
                wall_ms: config.time_limit_ms,
                ..crate::engine::ProgramLimits::default().into()
            },
            args: config.args,
            program: config.program,
        },
        engine: on,
        optimized,
        profile: None,
        reporter: EndReport::stderr(json),
        module: Module::wasm(program),
        site: None,
        c,
        durable: Some(Held {
            id: id.to_owned(),
            engine,
            resumed: true,
        }),
    })
}
