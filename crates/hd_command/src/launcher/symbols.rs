//! Has the program `hd` tell a profiler of the system what the code of the user's
//! programs is (`selfhost/src/command/symbols.hd`), for `HD_PROFILE`.

use std::sync::{Mutex, PoisonError};

use hd_base::wire::Writer;
use hd_host::Loaded;

/// How many modules the profiler knows, for one that starts to run at a time.
static KNOWN: Mutex<u64> = Mutex::new(0);

/// The module that `hd --symbols` asks for.
static LOADED: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// Starts the program `hd` for the module `loaded`, which waits: a program that ends by a
/// signal is known then too.
///
/// cost: a start of `hd` for each module, with a profiler alone.
pub(crate) fn tell(loaded: &Loaded<'_>) -> Result<(), String> {
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let mut out = Writer::default();
    out.u64(*known);
    out.u64(loaded.code.as_ptr() as u64);
    out.u64(loaded.code.len() as u64);
    out.blob(loaded.entries.as_flattened());
    out.blob(loaded.funcs.as_flattened());
    out.blob(loaded.colds.as_flattened().as_flattened());
    out.blob(loaded.names);
    *crate::lock(&LOADED) = out.bytes;
    if super::again("--symbols")? != 0 {
        return Err("the profiler does not know the program".to_owned());
    }
    *known += 1;
    Ok(())
}

/// The job `symbols`.
pub(crate) fn told() -> Vec<u8> {
    std::mem::take(&mut *crate::lock(&LOADED))
}
