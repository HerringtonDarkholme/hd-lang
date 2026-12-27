//! A program's module, which stands alone: it carries the positions that a
//! panic's report names (`docs/compiler/back-half.md` "Positions"), so it runs
//! the same from `hd run`, from `build/` and from an installation. A build of
//! the same inputs takes the stored one (#1510).

use hd_cache::CacheStore;
use hd_driver::{BuildProfile, CachePlace, Goal};

use crate::asked::cache;
use crate::report::{self, Diag};
use crate::{Pipeline, disk};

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

/// Whether `hd build` writes `NAME.wat` beside each module (`HD_WAT`): its
/// text, every function by hd's own name, runtime helpers included
/// (`call $rt:retain`), one instruction per line, so `scripts/ir-audit.py DIR`
/// reads the bench programs as it reads the stage baselines (#1973). Such a
/// build records its instruction origins, which bypasses the stored artifact.
pub(crate) fn writes_text() -> bool {
    std::env::var_os("HD_WAT").is_some()
}

/// The text of `wasm`, with `names` for its functions.
///
/// cost: the text.
fn text(mut wasm: Vec<u8>, names: &[(u32, &str)]) -> Result<String, String> {
    report::name_functions(&mut wasm, names)?;
    wasmprinter::print_bytes(wasm).map_err(|e| e.to_string())
}

/// The module of `program`, kept in `store` at `place` once it is built
/// (#1510), and what its build reports; none when that has an error.
///
/// cost: with nothing changed one lookup, no per-module entry. A build that writes its text (`HD_WAT`) builds, for the
/// functions' names.
pub(crate) fn artifact(
    program: &disk::Program,
    settings: (BuildProfile, Pipeline),
    place: Option<CachePlace>,
    store: &dyn CacheStore,
) -> Result<(Vec<Diag>, Option<Artifact>), String> {
    if let Some(wasm) = place.and_then(|place| place.read(store)) {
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
        let origins = out.instruction_origins.iter();
        let names: Vec<_> = origins.map(|f| (f.index, f.name.as_str())).collect();
        Some(text(wasm.clone(), &names).map_err(|e| format!("HD_WAT: {e}"))?)
    };
    let native_profile = hd_run::NativeProfiler::from_env().is_some();
    let span = hd_base::trace::span("phase", || "positions section".to_owned());
    let section = positions.section(&wasm, &|file| program.sources.display(file))?;
    drop(span);
    hd_run::frames::cut_inlined(&mut wasm);
    if native_profile {
        wasm.extend(section);
        let table = hd_run::frames::LineTable::parse(&wasm)?;
        let names: Vec<_> = table.function_names().collect();
        report::name_functions(&mut wasm, &names)?;
        hd_run::frames::cut_names(&mut wasm);
    } else {
        hd_run::frames::cut_names(&mut wasm);
        wasm.extend(section);
    }
    // Only a build that reported nothing: a hit reports nothing either.
    if diags.is_empty() {
        cache::put(place, program, store, &wasm);
    }
    let artifact = Artifact {
        wasm,
        text,
        c_tables: program.c_tables.then_some(out.c_tables),
    };
    Ok((diags, Some(artifact)))
}
