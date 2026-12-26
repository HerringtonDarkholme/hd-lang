//! Fetches the C libraries that a program's packages lack
//! (`cli.host.c.asset.*`). The package stage fetches and verifies them
//! (`selfhost/src/deps/assets.hd`); this asks the compiler which of them the
//! application grants, since only those are fetched.

use std::path::{Path, PathBuf};

use hd_deps::{Edits, Mode, Remote};

use crate::disk::{self, Program};
use crate::native_assets::Pins;
use crate::report::{self, Diag};

/// A failure of the package stage itself, or what a library lacks.
fn failed(message: &str) -> Vec<Diag> {
    vec![Diag::error(None, message)]
}

/// Fetches the libraries that `loaded`, the packages in `directories`, still
/// needs, records their pins in `hd.sum` (`cli.dep.build-records`), and loads
/// the packages again. Gives each program's problems with it.
pub(crate) fn fetch_missing(
    remote: &mut Remote,
    directories: &[&Path],
    loaded: &mut hd_deps::Loaded,
) -> Result<Vec<Vec<Diag>>, String> {
    let mut problems = vec![Vec::new(); loaded.programs.len()];
    let mut starts: Vec<(hd_deps::Start, Vec<usize>)> = Vec::new();
    for (i, program) in loaded.programs.iter().enumerate() {
        let Some(start) = program.as_ref().ok().and_then(|p| p.fetches.as_ref()) else {
            continue;
        };
        match starts
            .iter_mut()
            .find(|(s, _)| s.sum_directory == start.sum_directory)
        {
            Some((_, programs)) => programs.push(i),
            None => starts.push((start.clone(), vec![i])),
        }
    }
    let mut changed = false;
    for (start, programs) in starts {
        // The members of a command's one package are itself.
        let members = if directories == start.members {
            loaded.clone()
        } else {
            let members: Vec<&Path> = start.members.iter().map(PathBuf::as_path).collect();
            remote.load(&members, None, Mode::Verify)?
        };
        match fetch(remote, members) {
            Ok(pins) if pins.is_empty() => {}
            Ok(pins) => {
                changed = true;
                record(&start.sum_directory.join("hd.sum"), pins)?;
            }
            Err(diags) => {
                for i in programs {
                    problems[i].clone_from(&diags);
                }
            }
        }
    }
    if changed {
        *loaded = remote.load(directories, None, Mode::Verify)?;
    }
    Ok(problems)
}

/// Adds `pins` to the `hd.sum` at `path`.
fn record(path: &Path, pins: Pins) -> Result<(), String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut sum = hd_deps::Sum::parse(&text).map_err(|e| e.message)?;
    sum.entries.extend(pins);
    crate::dep_cmd::write_files(&[(path.to_path_buf(), sum.text()?)])
}

/// The same for a dependency command, which writes `hd.sum` itself: the pins
/// that the packages in `members` lack.
pub(crate) fn prepare(
    remote: &mut Remote,
    members: &[PathBuf],
    edited: Option<Edits<'_>>,
) -> Result<Pins, Vec<Diag>> {
    let members: Vec<&Path> = members.iter().map(PathBuf::as_path).collect();
    let loaded = (remote.load(&members, edited, Mode::Record)).map_err(|e| failed(&e))?;
    if !(loaded.programs.iter().flatten()).any(|p| p.fetches.is_some()) {
        return Ok(Pins::new());
    }
    fetch(remote, loaded)
}

/// Fetches what the programs of `loaded` are granted and lack.
fn fetch(remote: &mut Remote, loaded: hd_deps::Loaded) -> Result<Pins, Vec<Diag>> {
    let programs = disk::programs(loaded, std::time::SystemTime::now()).map_err(|e| failed(&e))?;
    let mut pins = Pins::new();
    let mut found = Pins::new();
    for program in programs {
        let program = program.map_err(|e| failed(&e))?;
        pins.extend(program.pins.clone());
        let granted = granted(&program)?;
        let mut wanted = Vec::new();
        for provider in &granted {
            wanted.push(
                program
                    .library(provider.package, &provider.library, &provider.trait_path)
                    .ok_or_else(|| failed("a selected C provider has no package"))?,
            );
        }
        let new = (remote
            .fetch_libraries(&wanted, &pins)
            .map_err(|e| failed(&e))?)
        .map_err(|why| vec![Diag::error(why.code, &why.message)])?;
        pins.extend(new.clone());
        found.extend(new);
    }
    Ok(found)
}

/// The C providers of `program`'s packages whose traits it grants.
fn granted(program: &Program) -> Result<Vec<hd_driver::GrantedCProvider>, Vec<Diag>> {
    let root = program.package_dir.as_deref().unwrap_or(Path::new("."));
    let grants = crate::caps::grants(&program.capabilities, root, &[]);
    let store = crate::disk_store();
    let host = hd_driver::Host {
        executor: crate::executor(),
        ..hd_driver::Host::serial(program.std, &program.sources, &store)
    };
    let packages = hd_driver::Packages {
        c_tables: false,
        entry_capabilities: false,
        ..program.packages()
    };
    let (output, granted) =
        hd_driver::granted_c_providers(&host, &program.package, &packages, &|selectors| {
            grants.consent.package_selectors(selectors).is_ok()
        });
    if output.diags.has_errors() {
        return Err(report::from_output(&output, None));
    }
    Ok(granted)
}
