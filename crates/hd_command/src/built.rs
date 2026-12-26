//! A program's module, which stands alone: it carries the positions that a
//! panic's report names (`docs/compiler/back-half.md` "Positions"), so it runs
//! the same from `hd run`, from `build/` and from an installation. A build of
//! the same inputs takes the stored one (#1510).

use std::time::Instant;

use hd_cache::CacheStore;
use hd_driver::{BuildProfile, Goal, Host};
use hd_host_abi::c::Table;

use crate::report::{Diag, Reporter};
use crate::{Pipeline, Wall, disk, engine, executor, wat};

/// A module, with what else its build gave.
pub(crate) struct Artifact {
    pub(crate) wasm: Vec<u8>,
    /// Its text, when `HD_WAT` asks for it.
    pub(crate) text: Option<String>,
    /// The C-bound host traits of the root package, when the program asked
    /// for them (`Program::c_tables`) and the module is no stored one: each
    /// its path, its library and its table.
    pub(crate) c_tables: Option<Vec<(String, String, Table)>>,
}

/// The module of `program`, stored in and replayed from `store`, and what
/// its build reports; none when that has an error.
///
/// cost: with nothing changed one lookup beside the stamp table, no
/// per-module entry. A build that writes its text (`HD_WAT`) builds, for the
/// functions' names.
pub(crate) fn artifact(
    program: &disk::Program,
    settings: (BuildProfile, Pipeline),
    store: &dyn CacheStore,
) -> Result<(Vec<Diag>, Option<Artifact>), String> {
    let stored =
        stored_key(program, settings, store, "cli-build-artifact-v1").filter(|_| !wat::requested());
    if let Some(wasm) = stored.and_then(|(key, client)| key.read_program(store, client)) {
        let artifact = (!program.problems.iter().any(Diag::is_error)).then_some(Artifact {
            wasm,
            text: None,
            c_tables: None,
        });
        return Ok((program.problems.clone(), artifact));
    }
    let goal = Goal::Program {
        entry: program.entry.clone(),
    };
    let (diags, out) = crate::output_of(program, &goal, settings, false, store);
    let Some(out) = out else {
        return Ok((diags, None));
    };
    let positions = out.positions(&mut hd_driver::PositionPool::default());
    let mut wasm = out.wasm.ok_or("no Wasm produced")?;
    // The text is the module's as built, before its names are cut, with
    // every function's name from the build's origins.
    let text = if out.instruction_origins.is_empty() {
        None
    } else {
        let names: Vec<(u32, &str)> = out
            .instruction_origins
            .iter()
            .map(|f| (f.index, f.name.as_str()))
            .collect();
        Some(wat::text(&wasm, &names).map_err(|e| format!("HD_WAT: {e}"))?)
    };
    let native_profile = hd_run::NativeProfiler::from_env().is_some();
    let span = hd_base::trace::span("phase", || "positions section".to_owned());
    let section = positions_section(&positions, &wasm, &program.sources);
    drop(span);
    hd_run::frames::cut_inlined(&mut wasm);
    if native_profile {
        wasm.extend(section);
        wasm = wat::for_native_profiler(&wasm)?;
        hd_run::frames::cut_names(&mut wasm);
    } else {
        hd_run::frames::cut_names(&mut wasm);
        wasm.extend(section);
    }
    // Only a build that reported nothing: a hit reports nothing either.
    if let Some((key, client)) = stored
        && diags.is_empty()
    {
        key.write_program(store, client, &wasm);
    }
    let artifact = Artifact {
        wasm,
        text,
        c_tables: program.c_tables.then_some(out.c_tables),
    };
    Ok((diags, Some(artifact)))
}

/// The key of what a client keeps of `program`'s build, `client_tag` naming
/// what. It holds the inputs of the program build, and what the CLI reads
/// besides them, a package's manifest text (`caps::required`, which a
/// single-file program skips). The module is a function of these: the
/// positions in it come from the same sources. A single file (`hd FILE`) and
/// standard input take it too: the file has a stamp and the input's is its
/// text's hash.
pub(crate) fn stored_key(
    program: &disk::Program,
    (profile, pipeline): (BuildProfile, Pipeline),
    store: &dyn CacheStore,
    client_tag: &str,
) -> Option<(hd_driver::ResultKey, hd_base::Hash128)> {
    let clock = Wall(Instant::now());
    let host = Host {
        std: program.std,
        render_tir: &[],
        sources: &program.sources,
        store,
        clock: &clock,
        executor: executor(),
    };
    let packages = hd_driver::Packages {
        build_profile: profile,
        target: pipeline.target,
        level: pipeline.level,
        features: pipeline.features,
        ..program.packages()
    };
    let goal = Goal::Program {
        entry: program.entry.clone(),
    };
    let key = hd_driver::result_key(&host, &program.package, &packages, &goal)?;
    let mut client = hd_base::StableHasher::new(client_tag);
    match crate::manifest_text(program) {
        Some(text) => client.hash(hd_base::hash128(&text)),
        None => client.u8(0),
    }
    // Default clients remain byte-for-byte unchanged. Profile artifacts retain
    // native symbol names and must not share a client with stripped builds.
    if hd_run::NativeProfiler::from_env().is_some() {
        client.u8(1);
    }
    Some((key, client.finish()))
}

/// The key of a native image of `program`, whose tag has the native
/// compiler's settings; none for a build whose inputs have no key.
pub(crate) fn image_key(
    program: &disk::Program,
    settings: (BuildProfile, Pipeline),
    store: &dyn CacheStore,
    tag: &str,
) -> Option<hd_base::Hash128> {
    stored_key(program, settings, store, tag)
        .map(|(key, client)| key.entry(client))
        .filter(|key| key.0 != 0)
}

/// The `hd.positions` section of `wasm`: each row of its line table resolved
/// to the file, line and function name that a frame prints, and whether it is
/// an operation at a literal's default type (`flow.panic.report.fallback`). A
/// function the run did not check, or a `@track_caller` function's
/// (`fn.caller.frames`), is left out, and a row it cannot resolve has line 0.
fn positions_section(
    positions: &hd_driver::Positions,
    wasm: &[u8],
    src: &disk::DiskSources,
) -> Vec<u8> {
    let Ok(table) = hd_run::frames::LineTable::parse(wasm) else {
        return Vec::new();
    };
    let (mut funcs, mut inlined, mut fallback) = (Vec::new(), Vec::new(), Vec::new());
    for (f, item, rows) in table.functions() {
        // The function's body, found once for all of its rows.
        let body = positions.body(&item);
        let hidden = body.as_ref().is_some_and(hd_driver::BodyAt::hidden);
        // An inlined copy's frames come first, and stay in a function whose
        // own is left out: glue or an export may hold a copy.
        for (k, row) in rows.iter().enumerate() {
            let key = (f, u32::try_from(k).unwrap_or(u32::MAX));
            // What panics is the innermost frame.
            let local = match row.as_slice() {
                [own] if !hidden => body.as_ref().and_then(|b| b.fallback(own.inst)),
                [callee, _, ..] => positions.fallback(&callee.item, callee.inst),
                _ => None,
            };
            if let Some(local) = local {
                fallback.push((key, local.map(str::to_owned)));
            }
            let Some((_, callees)) = row.split_last() else {
                continue;
            };
            // A frame that prints nothing is left out: a `@track_caller`
            // function's, and one without a line.
            let frames = callees.iter().filter_map(|a| {
                let (file, line) = (!positions.hidden(&a.item))
                    .then(|| positions.line(&a.item, a.inst))
                    .flatten()?;
                Some((src.display(file), positions.name(&a.item), line))
            });
            let frames: Vec<_> = frames.collect();
            if !frames.is_empty() {
                inlined.push((key, frames));
            }
        }
        if hidden {
            continue;
        }
        // A row's own frame is its last.
        let at: Vec<Option<(&str, u32)>> = rows
            .iter()
            .map(|r| r.last().and_then(|a| body.as_ref()?.line(a.inst)))
            .collect();
        let Some(&(file, _)) = at.iter().flatten().next() else {
            continue;
        };
        let lines = at.iter().map(|x| x.map_or(0, |(_, l)| l)).collect();
        funcs.push((f, src.display(file), positions.name(&item), lines));
    }
    hd_run::frames::positions_section(&funcs, &inlined, &fallback)
}

/// The build a ported stage's image is (`selfhost.rs`): release, for the
/// engine that runs it. A module for Wasmtime may hold instructions V8 has
/// not, as those of wide arithmetic.
fn stage_settings(engine: engine::EngineKind) -> (BuildProfile, Pipeline) {
    (BuildProfile::Release, Pipeline::of(engine, true))
}

/// The key of a ported stage's image: its build's inputs ([`stored_key`]) and
/// the native compiler's settings.
pub(crate) fn stage_image_key(program: &disk::Program) -> Option<hd_base::Hash128> {
    let store = hd_cache::DeferredStore::new(crate::disk_store());
    let native = hd_base::trace::span("phase", || "selfhost native key".to_owned());
    let tag = format!(
        "selfhost-stage-v1:{:032x}",
        engine::stage_image_key().ok()?.0
    );
    drop(native);
    image_key(program, stage_settings(engine::STAGE_ENGINE), &store, &tag)
}

/// A ported stage's module, built by this `hd`'s Rust stages. What its build
/// says goes to `rep`.
pub(crate) fn stage(program: &disk::Program, rep: &mut Reporter) -> Result<Vec<u8>, String> {
    let store = hd_cache::DeferredStore::new(crate::disk_store());
    let (diags, artifact) = artifact(program, stage_settings(engine::STAGE_ENGINE), &store)?;
    rep.diags(&diags);
    artifact
        .map(|a| a.wasm)
        .ok_or_else(|| "it does not build".to_owned())
}
