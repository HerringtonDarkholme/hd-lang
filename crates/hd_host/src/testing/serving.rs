//! The program that makes the host calls of an instance which may not make them itself
//! (`crate::served`), for a process that is no `hd`: one that embeds the engine has to
//! offer it.

use std::path::{Path, PathBuf};

use hd_base::{Hash128, StableHasher};

/// Writes the image of the program `wasm`, a release build for `native` with the lines of
/// its panics, into the folder `kept`, and says where. Its name tells the program and the
/// engine, so the next process finds it.
///
/// # Errors
/// It does not compile, or the file cannot be written.
///
/// cost: one compile on two threads, or one look at a file.
pub fn image(mut wasm: Vec<u8>, kept: &Path) -> Result<PathBuf, String> {
    let mut of = StableHasher::new("serving-v1");
    of.hash(crate::precompile_key(false)?);
    of.bytes(&wasm);
    let key = of.finish();
    let at = kept.join(format!("serving-{:032x}.native", key.0));
    if at.exists() {
        return Ok(at);
    }
    hd_run::cut_section(&mut wasm, "hd.inlined");
    hd_run::cut_section(&mut wasm, "hd.names");
    let machine = crate::precompile_program(&wasm, 2, false)?;
    let image = hd_run::artifact::encode(machine, &wasm, Hash128(1))?;
    // Whole under its name, or not there: two processes may make it at once.
    let part = kept.join(format!("serving-{}.part", std::process::id()));
    std::fs::create_dir_all(kept)
        .and_then(|()| std::fs::write(&part, image))
        .and_then(|()| std::fs::rename(&part, &at))
        .map_err(|e| format!("{}: {e}", at.display()))?;
    Ok(at)
}
