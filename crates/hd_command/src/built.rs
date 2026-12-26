//! A program's module, which stands alone: it carries the positions that a
//! panic's report names (`crates/hd_mono/DESIGN.md` "Positions"), so it runs
//! the same from `hd run`, from `build/` and from an installation. A build of
//! the same inputs takes the stored one (#1510).

use hd_cache::CacheStore;
use hd_driver::{BuildProfile, Goal, ResultKey};

use crate::doc_include::Trace;
use crate::kept::{self, Holds};
use crate::report::Diag;
use crate::{Pipeline, disk, wat};

/// A module, with what else its build gave.
pub(crate) struct Artifact {
    pub(crate) wasm: Vec<u8>,
    /// Its text, when `HD_WAT` asks for it.
    pub(crate) text: Option<String>,
    /// The C-bound host traits of the root package, when the program asked
    /// for them (`Program::c_tables`) and the module is no stored one: each
    /// its path, its library and its table.
    pub(crate) c_tables: Option<Vec<u8>>,
}

/// The module of `program`, kept in `store` once it is built (#1510), and
/// what its build reports; none when that has an error.
///
/// cost: with nothing changed one lookup, no per-module entry. A build that writes its text (`HD_WAT`) builds, for the
/// functions' names.
pub(crate) fn artifact(
    program: &disk::Program,
    settings: (BuildProfile, Pipeline),
    store: &dyn CacheStore,
) -> Result<(Vec<Diag>, Option<Artifact>), String> {
    let key = key(program, settings, "program");
    if let Some(wasm) = kept::read(program, key, Holds::Program, store) {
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
    let (diags, out) = crate::output_of(program, &goal, settings, store);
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
    if diags.is_empty() {
        kept::write(
            program,
            key,
            Holds::Program,
            store,
            Some(&Trace::default()),
            &wasm,
        );
    }
    let artifact = Artifact {
        wasm,
        text,
        c_tables: program.c_tables.then_some(out.c_tables),
    };
    Ok((diags, Some(artifact)))
}

/// The key of what is made of a build of `program`, `what` naming it. The
/// module is a function of these: the positions in it come from the same
/// sources.
pub(crate) fn key(
    program: &disk::Program,
    (profile, pipeline): (BuildProfile, Pipeline),
    what: &str,
) -> Option<ResultKey> {
    // The features as the build reads them: a run that spells out those of
    // its engine, as `hd run` does, builds what `hd build` does.
    let features = hd_driver::Packages {
        target: pipeline.target,
        features: pipeline.features,
        ..program.packages()
    }
    .wasm_features();
    let mut job = hd_base::StableHasher::new(what);
    let Pipeline { target, level, .. } = pipeline;
    job.str(&format!("{profile:?} {target:?} {level:?} {features:?}"));
    // A module for a native profile keeps the names of its functions.
    job.u8(u8::from(hd_run::NativeProfiler::from_env().is_some()));
    program.key(&program.sources, job)
}

/// The key of a native image of `program`, whose tag has the native
/// compiler's settings; none for a build whose inputs have no key.
pub(crate) fn image_key(
    program: &disk::Program,
    settings: (BuildProfile, Pipeline),
    tag: &str,
) -> Option<hd_base::Hash128> {
    let key = key(program, settings, tag)?.entry(hd_base::Hash128(0));
    Some(key).filter(|key| key.0 != 0)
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
