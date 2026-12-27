//! The jobs with which the program `hd` keeps whole results, such as a report
//! or a module (#1510). It says what each is made of and where it is
//! (`selfhost/src/command/basis.hd`); this side reads and writes bytes.
//!
//! cost: one lookup or one entry for each result.

use std::sync::OnceLock;

use hd_base::Hash128;
use hd_base::wire::{Reader, Writer};
use hd_cache::CacheStore;
use hd_driver::CachePlace;

use super::{build, whole};
use crate::disk::Program;

/// Where the cache has a result.
pub(crate) fn place(r: &mut Reader<'_>) -> CachePlace {
    let (toolchain, key) = (r.hash(), r.hash());
    CachePlace::new(toolchain, key, r.u8() == 1)
}

/// Where to keep what a job makes, if anywhere.
pub(crate) fn maybe(r: &mut Reader<'_>) -> Option<CachePlace> {
    (r.u8() == 1).then(|| place(r))
}

/// `compiler`: the parts of this toolchain that a result depends on, and
/// whether results are kept. `HD_VERIFY` asks for the checks of a build,
/// `HD_WAT` for its text and `HD_PROFILE` for the names of its functions.
pub(super) fn compiler() -> Result<Vec<u8>, String> {
    static HD: OnceLock<Hash128> = OnceLock::new();
    let std = crate::stdlib::library()?;
    let mut out = Writer::default();
    out.str(&hd_driver::compiler());
    out.hash(std.hash);
    out.hash(*HD.get_or_init(|| hd_base::hash128(hd_stages::HD)));
    let asked = std::env::var_os("HD_VERIFY").is_some()
        || crate::built::writes_text()
        || hd_run::NativeProfiler::from_env().is_some();
    out.u8(u8::from(!asked));
    Ok(out.bytes)
}

/// `found`: what the cache has at each of the places that the job names.
pub(super) fn found(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let places: Vec<_> = (0..r.count()).map(|_| place(r)).collect();
    whole(r)?;
    let store = crate::last_store();
    let mut out = Writer::default();
    out.len_of(&places);
    for place in places {
        let bytes = place.read(&store);
        out.u8(bytes.is_some().into());
        if let Some(bytes) = bytes {
            out.blob(&bytes);
        }
    }
    crate::publish_last(store);
    Ok(out.bytes)
}

/// `keep`: keeps each result, unless a file of the program that it is made of
/// changed since it was loaded.
pub(super) fn keep(r: &mut Reader<'_>) -> Result<Vec<u8>, String> {
    let results: Vec<_> = (0..r.count())
        .map(|_| {
            let place = place(r);
            let of = (r.u8() == 1).then(|| build::number(r));
            (place, of, r.blob())
        })
        .collect();
    whole(r)?;
    let store = crate::last_store();
    for (place, of, bytes) in results {
        let changed = match of {
            Some(of) => build::kept().program(of)?.changed(),
            None => false,
        };
        if !changed {
            place.write(&store, bytes);
        }
    }
    crate::publish_last(store);
    Ok(Vec::new())
}

/// Keeps `bytes`, which a job made of `program`, unless a file of it changed.
pub(crate) fn put(
    place: Option<CachePlace>,
    program: &Program,
    store: &dyn CacheStore,
    bytes: &[u8],
) {
    if let Some(place) = place.filter(|_| !program.changed()) {
        place.write(store, bytes);
    }
}
